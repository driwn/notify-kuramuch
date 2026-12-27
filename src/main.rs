//! Mister Kuramych: a cat that stays above all windows and shows messages nobody has answered yet.
#![windows_subsystem = "windows"]

mod browsers;
mod canvas;
mod chats;
mod clipboard;
mod community;
mod crash;
mod http;
mod inbox;
mod layout;
#[cfg(test)]
mod leak;
mod mail;
mod notices;
mod pages;
mod paint;
mod registry;
mod render;
mod report;
mod secrets;
mod settings;
mod sprite;
mod stage;
mod telegram;
mod text;
mod tray;
mod update;
mod web;
mod wire;
mod wizard;
mod worker;

use inbox::{Inbox, Key, Pose, Source};
use layout::{carried, clamp_corner, fitting, lifted, Hit, CAT_H, CAT_W, ROWS, SIZES};
use paint::Painter;
use settings::{log, Settings};
use stage::Stage;
use std::{
    cell::RefCell,
    ffi::c_void,
    mem::size_of,
    sync::mpsc::{channel, Receiver, Sender},
    time::{Duration, Instant},
};
use tray::{Tray, WM_TRAY};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Diagnostics::Debug::MessageBeep, LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};
use worker::{Dismiss, Event};

const WM_EVENT: u32 = WM_APP + 1;
/// Sent by a second copy of the program before it leaves: the user is looking for the cat.
const WM_HELLO: u32 = WM_APP + 5;
const DRAG_FROM: i32 = 4;
const HAPPY: Duration = Duration::from_secs(4);
const ANSWER: Duration = Duration::from_secs(20);
/// Right after the cards have moved by themselves a click may hit not what the person was aiming at.
const SETTLE: Duration = Duration::from_millis(500);
/// How often GitHub is asked for a new version, and how soon after the start.
const ASK_EVERY: Duration = Duration::from_secs(3600);
const FIRST_ASK: Duration = Duration::from_secs(15);
/// Memory is written to the log every time it has grown by so many MB.
const GROWN: i64 = 4;
/// Without smooth motion everything arrives in one step.
const STEP: f32 = 5.0;

struct Press {
    hit: Hit,
    /// The card under the mouse.
    key: Option<Key>,
    cursor: (i32, i32),
    corner: (i32, i32),
    /// The cat is being dragged.
    moved: bool,
    /// Where the mouse was the last time, and the longest way it has been from the start.
    last: i32,
    far: i32,
}

/// What has to be done after a click, once the app is no longer borrowed.
enum Click {
    /// Open a page or a program, in this browser if it is a page.
    Open(String, Option<browsers::Browser>),
    /// Show the cat's own window, on this chat.
    Window(Source, Option<u64>),
    CopyReport,
}

/// The button under the cat.
enum Offer {
    /// No button: this version is the latest, as far as he knows.
    Nothing,
    Update(update::Release),
    Busy,
    /// It did not work, the person can take the file from the site.
    ByHand,
}

impl Offer {
    fn label(&self) -> Option<String> {
        match self {
            Offer::Nothing => None,
            Offer::Update(r) => Some(format!("Обновить до {}", r.name())),
            Offer::Busy => Some("Обновляюсь…".into()),
            Offer::ByHand => Some("Скачать самому".into()),
        }
    }

    #[cfg(test)]
    fn labels() -> Vec<String> {
        let long = Offer::Update(update::Release::sample([10, 10, 10]));
        [long, Offer::Busy, Offer::ByHand].iter().filter_map(Offer::label).collect()
    }
}

/// What the setup window wants to know.
#[derive(Default)]
struct News {
    /// The new version is in place, this one has to end.
    leave: bool,
    /// Accounts that have been signed in to.
    joined: Vec<Source>,
    /// Sources that have become visible or invisible.
    notes: Vec<(Source, Option<String>)>,
}

struct App {
    hwnd: HWND,
    painter: Painter,
    stage: Stage,
    settings: Settings,
    inbox: Inbox,
    corner: (i32, i32),
    press: Option<Press>,
    /// Why a source cannot be seen, in the order of Source::ALL.
    notes: [Option<String>; Source::COUNT],
    workers: [Option<Sender<Dismiss>>; Source::COUNT],
    /// Events of threads started with older settings are ignored.
    generation: [u32; Source::COUNT],
    /// Sources of the cat's own window that have to be turned on or off there.
    pages: Vec<(Source, bool)>,
    events_in: Sender<(u32, Source, Event)>,
    events: Receiver<(u32, Source, Event)>,
    offer: Offer,
    steps_in: Sender<update::Step>,
    steps: Receiver<update::Step>,
    ask_at: Instant,
    /// He has run long enough to be sure that this version works here.
    settled: bool,
    dismissed: String,
    happy_until: Option<Instant>,
    /// When messages last moved the cards.
    shifted: Option<Instant>,
    /// There was a crash and the report is not copied yet.
    crashed: bool,
    /// The answer to copying the report, and until when it is shown.
    answer: Option<(&'static str, Instant)>,
    last_tick: Instant,
    last_full: Option<Instant>,
    last_second: Instant,
    pause: u32,
    /// Memory last written to the log, in MB, and whether the setup window was open then.
    memory: (i64, bool),
    tray: Tray,
    /// Windows sends this message when the taskbar starts again.
    taskbar: u32,
}

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

/// Skips the call when the app is already borrowed: Windows may re-enter the window procedure.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

impl App {
    /// Drawn and in his place, but not watching anything yet.
    fn new(hwnd: HWND, settings: Settings) -> Result<Self> {
        let (events_in, events) = channel();
        let (steps_in, steps) = channel();
        let now = Instant::now();
        let mut app = App {
            hwnd,
            painter: Painter::new(scale_of_screen())?,
            stage: Stage::default(),
            corner: settings.corner.unwrap_or_else(default_corner),
            settings,
            inbox: Inbox::default(),
            press: None,
            notes: Default::default(),
            workers: Default::default(),
            generation: Default::default(),
            pages: Vec::new(),
            events_in,
            events,
            offer: Offer::Nothing,
            steps_in,
            steps,
            ask_at: now + FIRST_ASK,
            settled: false,
            dismissed: settings::load_dismissed(),
            happy_until: None,
            shifted: None,
            crashed: crash::unseen(),
            answer: None,
            last_tick: now,
            last_full: None,
            last_second: now,
            pause: 0,
            memory: (0, false),
            tray: Tray::new(hwnd),
            taskbar: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        };
        app.inbox.load_dismissed(&app.dismissed);
        if update::came_back() {
            app.answer = Some(("Новая версия здесь не заработала.\nЯ вернул старую, всё как прежде.", Instant::now() + ANSWER * 3));
        }
        app.resize();
        app.tick();
        app.place(app.corner);
        Ok(app)
    }

    /// The way events of a source take to this window.
    fn emitter(&self, source: Source) -> impl Fn(Event) + 'static {
        let (out, generation, window) = (self.events_in.clone(), self.generation[source as usize], self.hwnd.0 as isize);
        move |event| {
            if out.send((generation, source, event)).is_ok() {
                let _ = unsafe { PostMessageW(HWND(window as *mut c_void), WM_EVENT, WPARAM(0), LPARAM(0)) };
            }
        }
    }

    /// Starts watching a source with the current settings. The dropped sender makes the old thread finish.
    fn start(&mut self, source: Source) {
        let i = source as usize;
        self.generation[i] += 1;
        self.workers[i] = None;
        self.notes[i] = None;
        self.inbox.forget(source);
        let (orders, inbound) = channel();
        let emit = self.emitter(source);
        let s = &self.settings;
        match source {
            Source::Personal => return self.pages.push((source, s.personal.on)),
            Source::Max => return self.pages.push((source, s.max.on)),
            Source::Telegram if s.bot.is_some() => {
                let account = s.bot.clone();
                std::thread::spawn(move || account.map(|a| telegram::watch(a, inbound, emit)));
            }
            Source::Community if s.community.is_some() => {
                let account = s.community.clone();
                std::thread::spawn(move || account.map(|a| community::watch(a, inbound, emit)));
            }
            Source::Mail if s.mail.is_some() => {
                let account = s.mail.clone();
                std::thread::spawn(move || account.map(|a| mail::watch(a, inbound, emit)));
            }
            _ => return,
        }
        self.workers[i] = Some(orders);
    }

    fn take_events(&mut self) -> News {
        let mut news = News::default();
        let before = self.inbox.keys();
        while let Ok((generation, source, event)) = self.events.try_recv() {
            if generation != self.generation[source as usize] {
                continue;
            }
            match event {
                Event::SignedIn => {
                    news.joined.push(source);
                    if let Some(w) = self.settings.watched(source).filter(|w| !w.proven) {
                        w.proven = true;
                        settings::save(&self.settings);
                    }
                }
                Event::Snapshot(cards) => {
                    let had = !self.inbox.cards.is_empty();
                    self.inbox.replace(source, cards);
                    self.after_change(had);
                }
                Event::Problem(note) => {
                    let place = &mut self.notes[source as usize];
                    if *place != note {
                        log(&format!("{source:?}: {}", note.as_deref().unwrap_or("ok")));
                        *place = note.clone();
                        news.notes.push((source, note));
                    }
                }
            }
        }
        if before != self.inbox.keys() {
            self.shifted = Some(Instant::now());
        }
        self.ring();
        while let Ok(step) = self.steps.try_recv() {
            match step {
                update::Step::Checked(_) if matches!(self.offer, Offer::Busy) => {}
                update::Step::Checked(found) => self.offer = found.map_or(Offer::Nothing, Offer::Update),
                update::Step::Ready => news.leave = true,
                update::Step::Failed(why) => {
                    log(&format!("update: {why}"));
                    self.offer = Offer::ByHand;
                }
            }
        }
        news
    }

    /// Does something slow for the update in the background, the answer comes with `WM_EVENT`.
    fn aside(&self, work: impl FnOnce() -> Option<update::Step> + Send + 'static) {
        let (out, window) = (self.steps_in.clone(), self.hwnd.0 as isize);
        std::thread::spawn(move || {
            if let Some(step) = work() {
                if out.send(step).is_ok() {
                    let _ = unsafe { PostMessageW(HWND(window as *mut c_void), WM_EVENT, WPARAM(0), LPARAM(0)) };
                }
            }
        });
    }

    fn ask_for_updates(&self) {
        // Without the internet nothing changes on the screen: the messages matter, not this.
        self.aside(|| update::check().map_err(|e| log(&format!("update check: {e}"))).ok().map(update::Step::Checked));
    }

    fn update(&mut self) -> Option<Click> {
        match std::mem::replace(&mut self.offer, Offer::Busy) {
            Offer::Update(release) => {
                log(&format!("updating to {}", release.name()));
                self.aside(move || Some(update::fetch(&release).map_or_else(update::Step::Failed, |_| update::Step::Ready)));
                None
            }
            Offer::ByHand => {
                self.offer = Offer::ByHand;
                Some(Click::Open(update::PAGE.into(), None))
            }
            other => {
                self.offer = other;
                None
            }
        }
    }

    fn after_change(&mut self, had_cards: bool) {
        if had_cards && self.inbox.cards.is_empty() {
            self.happy_until = Some(Instant::now() + HAPPY);
        }
        let dismissed = self.inbox.dismissed_text();
        if dismissed != self.dismissed {
            settings::save_dismissed(&dismissed);
            self.dismissed = dismissed;
        }
    }

    /// Something cannot be seen. A crash that is over does not count.
    fn is_blind(&self) -> bool {
        self.notes.iter().any(Option::is_some)
    }

    fn note(&self) -> Option<String> {
        if let Some((answer, _)) = self.answer {
            return Some(answer.into());
        }
        yellow_card(self.notes.iter().flatten(), self.crashed)
    }

    fn ring(&mut self) {
        if self.inbox.ring(Instant::now()) && self.settings.sound {
            let _ = unsafe { MessageBeep(MB_ICONEXCLAMATION) };
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let dt = now.saturating_duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;
        if now.saturating_duration_since(self.last_second) >= Duration::from_secs(1) {
            self.last_second = now;
            self.every_second(now);
        }
        let note = self.note();
        let happy = self.happy_until.is_some_and(|t| now < t);
        let held = self.press.as_ref().is_some_and(|p| p.moved);
        let pose = if held { Pose::Held } else { self.inbox.pose(now, self.is_blind(), happy) };
        let dt = if self.settings.smooth { dt.min(0.25) } else { STEP };
        self.stage.advance(dt, &self.inbox.cards, note.as_deref(), pose);

        let button = self.offer.label();
        let button_changed = button != self.stage.button;
        self.stage.button = button;

        // Minutes on the cards change by themselves, so they are redrawn from time to time.
        let full = self.stage.rows_moving
            || button_changed
            || !self.settings.smooth
            || self.last_full.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(5));
        if full {
            self.last_full = Some(now);
        }
        if let Err(e) = self.painter.paint(&self.stage, now, !full).and_then(|_| self.show(!full)) {
            log(&format!("draw: {e}"));
            self.last_full = None;
        }
        let pause = if self.settings.smooth { self.stage.pause() } else { 1000 };

        if pause != self.pause {
            self.pause = pause;
            unsafe { SetTimer(self.hwnd, 1, pause, None) };
        }
    }

    fn every_second(&mut self, now: Instant) {
        self.ring();
        if !self.settled && crash::age().is_some_and(|age| age >= update::SETTLED) {
            self.settled = true;
            update::settled();
        }
        if now >= self.ask_at {
            self.ask_at = now + ASK_EVERY;
            self.ask_for_updates();
        }
        // The report may also have been copied in the setup window.
        self.crashed = self.crashed && crash::unseen();
        self.answer.take_if(|(_, until)| now >= *until);
        let note = self.note();
        let pose = self.inbox.pose(now, self.is_blind(), false);
        self.tray.show(pose, self.inbox.cards.len(), note.as_deref());
        let (mb, window) = (report::private_bytes() / 1_048_576, wizard::window().is_some());
        if mb >= self.memory.0 + GROWN || window != self.memory.1 {
            self.memory = (mb, window);
            log(&format!("memory {mb} MB, {} cards, setup window {}", self.inbox.cards.len(), if window { "open" } else { "closed" }));
        }
        // Other topmost windows may have covered the cat.
        let _ = unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }

    /// Hands the picture to Windows; only the changed part when just the cat has moved.
    fn show(&self, cat_only: bool) -> Result<()> {
        let size = SIZE { cx: self.painter.size.0, cy: self.painter.size.1 };
        let (right, bottom) = self.stand();
        let pos = POINT { x: right - size.cx, y: bottom - (ROWS * self.painter.scale).round() as i32 };
        let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
        let from = POINT::default();
        let (r, k) = (self.stage.cat_area(), self.painter.scale);
        let dirty = RECT {
            left: (r.x * k).floor() as i32,
            top: (r.y * k).floor() as i32,
            right: ((r.x + r.w) * k).ceil() as i32,
            bottom: ((r.y + r.h) * k).ceil() as i32,
        };
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            pptDst: &pos,
            psize: &size,
            hdcSrc: self.painter.dc,
            pptSrc: &from,
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: if cat_only { &dirty } else { std::ptr::null() },
            ..Default::default()
        };
        unsafe { UpdateLayeredWindowIndirect(self.hwnd, &info).ok() }
    }

    /// The bottom right corner of the cat on the screen.
    fn stand(&self) -> (i32, i32) {
        match self.stage.button {
            Some(_) => (self.corner.0, lifted(self.corner.1, work_area(self.corner), self.painter.scale)),
            None => self.corner,
        }
    }

    fn hit(&self, lp: LPARAM) -> Hit {
        let x = (lp.0 & 0xFFFF) as i16 as f32 / self.painter.scale;
        let y = (lp.0 >> 16 & 0xFFFF) as i16 as f32 / self.painter.scale;
        layout::layout(self.inbox.cards.len(), self.note().is_some()).hit(x, y)
    }

    fn key(&self, hit: Hit) -> Option<Key> {
        match hit {
            Hit::Card(i) | Hit::Close(i) => self.inbox.cards.get(i).map(|c| c.key),
            _ => None,
        }
    }

    fn press(&mut self, lp: LPARAM) {
        let mut hit = self.hit(lp);
        if matches!(hit, Hit::Card(_) | Hit::Close(_)) && self.shifted.is_some_and(|t| t.elapsed() < SETTLE) {
            hit = Hit::Nothing;
        }
        let cursor = cursor();
        self.press = Some(Press { hit, key: self.key(hit), cursor, corner: self.stand(), moved: false, last: cursor.0, far: 0 });
        unsafe { SetCapture(self.hwnd) };
    }

    fn drag(&mut self) {
        let Some(p) = self.press.as_mut().filter(|p| p.hit == Hit::Cat) else { return };
        let (now, scale) = (cursor(), self.painter.scale);
        p.far = p.far.max((now.0 - p.cursor.0).abs()).max((now.1 - p.cursor.1).abs());
        if p.far <= DRAG_FROM {
            return;
        }
        let first = !std::mem::replace(&mut p.moved, true);
        self.stage.hand += (now.0 - std::mem::replace(&mut p.last, now.0)) as f32 / scale;
        let corner = carried(p.corner, p.cursor, now, p.far, scale);
        self.place(corner);
        // Windows sends timers only when there is nothing else to do, and a moving mouse is a lot to do.
        if first || self.settings.smooth && self.last_tick.elapsed() >= Duration::from_millis(stage::HANGING as u64) {
            self.tick();
        }
    }

    /// The end of dragging, whoever has ended it.
    fn put_down(&mut self) {
        if self.press.take_if(|p| p.moved).is_some() {
            self.settings.corner = Some(self.corner);
            settings::save(&self.settings);
            self.resize(); // the screen may be another one now
            self.tick();
        }
    }

    /// Draws everything in the size from the settings, as far as the screen allows.
    fn resize(&mut self) {
        let scale = scale_of_screen();
        let scale = scale * fitting(self.settings.size, scale, room(self.corner)) as f32 / 100.0;
        if scale == self.painter.scale {
            return;
        }
        match Painter::new(scale) {
            Ok(p) => {
                self.painter = p;
                self.last_full = None;
                self.tick();
                self.place(self.corner);
            }
            Err(e) => log(&format!("size {scale}: {e}")),
        }
    }

    fn place(&mut self, corner: (i32, i32)) {
        let s = self.painter.scale;
        self.corner = clamp_corner(corner, desktop(), ((CAT_W * s) as i32, (CAT_H * s) as i32));
        if let Err(e) = self.show(false) {
            log(&format!("move: {e}"));
        }
    }

    fn release(&mut self, lp: LPARAM) -> Option<Click> {
        self.put_down();
        let p = self.press.take()?;
        let (index, open) = match self.hit(lp) {
            hit if hit != p.hit || self.key(hit) != p.key => return None,
            Hit::Close(i) => (i, false),
            Hit::Card(i) => (i, true),
            Hit::Update => return self.update(),
            Hit::Note if self.crashed => return self.answer.is_none().then_some(Click::CopyReport),
            // The window is where one signs in again.
            Hit::Note => return self.troubled_page().map(|s| Click::Window(s, None)),
            _ => return None,
        };
        let card = self.inbox.cards.get(index)?;
        let (key, url) = (card.key, card.url.clone());
        let own = matches!(key.source, Source::Personal | Source::Max);
        // Cards leave by themselves once answered, except those whose answer nobody will see.
        if !open || card.by_hand {
            self.inbox.dismiss(key);
            if own {
                web::dismiss(key);
            }
            if let Some(orders) = &self.workers[key.source as usize] {
                let _ = orders.send(Dismiss(key));
            }
            self.after_change(true);
        }
        if !open {
            return None;
        }
        let browser = browsers::find(&self.settings.browsers[key.source as usize]);
        if own {
            return Some(match browser {
                Some(b) => Click::Open(browsers::chat_page(key.source, key.id), Some(b)),
                None => Click::Window(key.source, Some(key.id)),
            });
        }
        (!url.is_empty()).then_some(Click::Open(url, browser))
    }

    /// The first page of the cat's own window that cannot be seen.
    fn troubled_page(&self) -> Option<Source> {
        [Source::Personal, Source::Max].into_iter().find(|s| self.notes[*s as usize].is_some())
    }

    fn apply(&mut self, new: Settings) {
        let corner = self.settings.corner;
        let old = std::mem::replace(&mut self.settings, Settings { corner, ..new });
        settings::save(&self.settings);
        self.resize();
        let s = &self.settings;
        let changed = [s.personal.on != old.personal.on, s.community != old.community, s.mail != old.mail, s.bot != old.bot, s.max.on != old.max.on];
        if s.bot != old.bot {
            telegram::forget();
        }
        for source in Source::ALL.into_iter().filter(|s| changed[*s as usize]) {
            self.start(source);
        }
    }
}

/// Hands over what `App::start` has left for the cat's own window. The app must not be borrowed:
/// the engine may call back at once.
fn update_pages() {
    let list = with_app(|a| {
        let list = std::mem::take(&mut a.pages);
        list.into_iter().map(|(source, on)| (source, on.then(|| a.emitter(source)))).collect::<Vec<_>>()
    });
    list.into_iter().flatten().for_each(|(source, emit)| web::set(source, emit));
}

/// Two lines at most: what cannot be seen, and where to click.
fn yellow_card<'a>(notes: impl Iterator<Item = &'a String>, crashed: bool) -> Option<String> {
    let mut lines: Vec<String> = notes.map(|n| n.chars().take(1).flat_map(char::to_uppercase).chain(n.chars().skip(1)).collect()).collect();
    if crashed {
        lines.truncate(1);
        match lines.first_mut() {
            // A click copies the report now.
            Some(line) => *line = pages::plain(line).to_owned(),
            None => lines.push(report::CRASHED.into()),
        }
        lines.push(report::CLICK.into());
    } else if lines.len() > 2 {
        let others = lines.len() - 1;
        lines.truncate(1);
        lines.push(format!("И ещё не вижу: {others}. Подробности в настройках"));
    }
    (!lines.is_empty()).then(|| lines.join("\n"))
}

fn cursor() -> (i32, i32) {
    #[cfg(test)]
    return tests::MOUSE.get();
    #[cfg(not(test))]
    real_cursor()
}

#[cfg_attr(test, allow(dead_code))]
fn real_cursor() -> (i32, i32) {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

/// All monitors together: left, top, right, bottom.
fn desktop() -> (i32, i32, i32, i32) {
    let m = |i| unsafe { GetSystemMetrics(i) };
    let (l, t) = (m(SM_XVIRTUALSCREEN), m(SM_YVIRTUALSCREEN));
    (l, t, l + m(SM_CXVIRTUALSCREEN), t + m(SM_CYVIRTUALSCREEN))
}

/// How many pixels a unit takes at the size of 100%.
fn scale_of_screen() -> f32 {
    unsafe { GetDpiForSystem() as f32 / 96.0 }
}

/// The height of the screen the cat sits on, without the taskbar.
fn room(corner: (i32, i32)) -> i32 {
    let (top, bottom) = work_area(corner);
    bottom - top
}

/// Top and bottom of that screen.
fn work_area(corner: (i32, i32)) -> (i32, i32) {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: corner.0 - 1, y: corner.1 - 1 }, MONITOR_DEFAULTTONEAREST);
        let _ = GetMonitorInfoW(monitor, &mut info);
    }
    (info.rcWork.top, info.rcWork.bottom)
}

/// The largest size the screen has room for.
fn largest_size() -> u32 {
    let corner = with_app(|a| a.corner).unwrap_or_else(default_corner);
    fitting(u32::MAX, scale_of_screen(), room(corner))
}

fn default_corner() -> (i32, i32) {
    let mut r = RECT::default();
    let found = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    if found.is_ok() {
        (r.right - 16, r.bottom - 4)
    } else {
        (800, 600)
    }
}

fn open_settings(hwnd: HWND, help: bool) {
    if let Some((s, notes)) = with_app(|a| (a.settings.clone(), a.notes.clone())) {
        if let Err(e) = wizard::open(hwnd, s, notes, help) {
            log(&format!("settings window: {e}"));
        }
    }
}

fn copy_report(hwnd: HWND) {
    let Some((s, notes)) = with_app(|a| (a.settings.clone(), a.notes.clone())) else { return };
    let done = report::copy(hwnd, &s, Some(&notes));
    with_app(|a| a.answer = Some((if done { report::COPIED } else { "Не получилось скопировать. Попробуйте ещё раз." }, Instant::now() + ANSWER)));
}

/// The icon built into the exe.
fn app_icon() -> HICON {
    const NUMBER: usize = 1; // set in build.rs
    unsafe { GetModuleHandleW(None).and_then(|m| LoadIconW(m, PCWSTR(NUMBER as *const u16))) }.unwrap_or_default()
}

/// The menu runs its own message loop, so the app must not be borrowed while it is open.
fn menu(hwnd: HWND) -> Result<()> {
    const SETTINGS: usize = 1;
    const SOUND: usize = 2;
    const SMOOTH: usize = 3;
    const AUTOSTART: usize = 4;
    const EXIT: usize = 5;
    const HELP: usize = 6;
    const HOME: usize = 7;
    const REPORT: usize = 8;
    const VK: usize = 9;
    const MAX: usize = 10;
    const SIZE: usize = 20;
    let most = largest_size();
    let size = with_app(|a| a.settings.size).unwrap_or(100).min(most);
    let (sound, smooth, vk, max) =
        with_app(|a| (a.settings.sound, a.settings.smooth, a.settings.personal.on, a.settings.max.on)).unwrap_or((true, true, false, false));
    let auto = settings::autostart();
    let mark = |on| if on { MF_STRING | MF_CHECKED } else { MF_STRING };
    let (x, y) = cursor();
    let chosen = unsafe {
        let m = CreatePopupMenu()?;
        AppendMenuW(m, MF_STRING | MF_GRAYED, 0, &HSTRING::from(concat!("Мистер Курамыч ", env!("CARGO_PKG_VERSION"))))?;
        AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null())?;
        if vk {
            AppendMenuW(m, MF_STRING, VK, w!("Открыть личку VK"))?;
        }
        if max {
            AppendMenuW(m, MF_STRING, MAX, w!("Открыть MAX"))?;
        }
        AppendMenuW(m, MF_STRING, SETTINGS, w!("Настройки…"))?;
        AppendMenuW(m, MF_STRING, HELP, w!("Помощь"))?;
        AppendMenuW(m, MF_STRING, REPORT, w!("Скопировать отчёт об ошибке"))?;
        AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null())?;
        AppendMenuW(m, MF_STRING, HOME, w!("Вернуть кота в угол экрана"))?;
        let sizes = CreatePopupMenu()?;
        for (i, percent) in SIZES.into_iter().enumerate() {
            let there = if percent > most { MF_GRAYED } else { MF_STRING };
            let name = format!("{percent}%{}", if percent == 100 { ", обычный" } else { "" });
            AppendMenuW(sizes, mark(percent == size) | there, SIZE + i, &HSTRING::from(name))?;
        }
        AppendMenuW(m, MF_POPUP, sizes.0 as usize, w!("Размер"))?;
        AppendMenuW(m, mark(sound), SOUND, w!("Звук"))?;
        AppendMenuW(m, mark(smooth), SMOOTH, w!("Плавная анимация"))?;
        AppendMenuW(m, mark(auto), AUTOSTART, w!("Запускать вместе с Windows"))?;
        AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null())?;
        AppendMenuW(m, MF_STRING, EXIT, w!("Выход"))?;
        let _ = SetForegroundWindow(hwnd); // otherwise the menu does not close on an outside click
        let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, hwnd, None).0 as usize;
        DestroyMenu(m)?;
        id
    };
    match chosen {
        SETTINGS => open_settings(hwnd, false),
        HELP => open_settings(hwnd, true),
        REPORT => copy_report(hwnd),
        VK | MAX => {
            web::show(if chosen == VK { Source::Personal } else { Source::Max }, None);
        }
        SOUND | SMOOTH | SIZE.. => {
            let now = with_app(|a| {
                let s = &mut a.settings;
                match chosen {
                    SOUND => s.sound = !s.sound,
                    SMOOTH => s.smooth = !s.smooth,
                    _ => s.size = SIZES.get(chosen - SIZE).copied().unwrap_or(s.size),
                }
                settings::save(s);
                a.resize();
                (a.settings.sound, a.settings.smooth, a.settings.size)
            });
            if let Some((sound, smooth, size)) = now {
                wizard::sync(sound, smooth, size);
            }
        }
        HOME => {
            with_app(|a| {
                a.place(default_corner());
                a.settings.corner = None;
                settings::save(&a.settings);
                a.resize();
            });
        }
        AUTOSTART => settings::set_autostart(!auto),
        EXIT => close(),
        _ => {}
    }
    Ok(())
}

extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            with_app(App::tick);
        }
        WM_EVENT => {
            // The setup window is told outside of the borrow: it redraws itself at once.
            if let Some(news) = with_app(App::take_events) {
                news.joined.into_iter().for_each(wizard::joined);
                news.notes.into_iter().for_each(|(source, note)| wizard::note(source, note));
                if news.leave {
                    close();
                }
            }
        }
        WM_TRAY => match lp.0 as u32 & 0xFFFF {
            WM_LBUTTONUP => open_settings(hwnd, false),
            WM_RBUTTONUP => {
                if let Err(e) = menu(hwnd) {
                    log(&format!("menu: {e}"));
                }
            }
            _ => {}
        },
        WM_HELLO => open_settings(hwnd, false),
        wizard::WM_SETTINGS => {
            let new = *unsafe { Box::from_raw(lp.0 as *mut Settings) };
            with_app(|a| a.apply(new));
            update_pages();
        }
        WM_LBUTTONDOWN => {
            with_app(|a| a.press(lp));
        }
        WM_MOUSEMOVE => {
            with_app(App::drag);
        }
        WM_LBUTTONUP => {
            let click = with_app(|a| a.release(lp)).flatten();
            unsafe {
                let _ = ReleaseCapture();
                match click {
                    Some(Click::CopyReport) => copy_report(hwnd),
                    Some(Click::Window(source, chat)) => {
                        web::show(source, chat);
                    }
                    Some(Click::Open(url, browser)) => browsers::open(hwnd, &url, browser.as_ref()),
                    None => {}
                }
            }
        }
        WM_RBUTTONUP => {
            if let Err(e) = menu(hwnd) {
                log(&format!("menu: {e}"));
            }
        }
        // Something else has taken the mouse: nobody will tell when the button goes up.
        WM_CAPTURECHANGED => {
            with_app(|a| {
                a.put_down();
                a.press = None;
            });
        }
        WM_DISPLAYCHANGE => {
            with_app(|a| {
                a.place(a.corner);
                a.resize();
            });
        }
        WM_CLOSE => close(),
        WM_ENDSESSION if wp.0 != 0 => {
            crash::closing();
            log("Windows is closing");
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        _ => {
            with_app(|a| {
                if msg == a.taskbar {
                    a.tray.forget();
                }
            });
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        }
    }
    LRESULT(0)
}

fn run() -> Result<()> {
    unsafe {
        let _single = CreateMutexW(None, true, w!("KotikNotifier"))?;
        let class = w!("Kotik");
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(first) = FindWindowW(class, PCWSTR::null()) {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
                let _ = PostMessageW(first, WM_HELLO, WPARAM(0), LPARAM(0));
            }
            return Ok(());
        }
        crash::start();
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: class,
            hIcon: app_icon(),
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW)?,
            ..Default::default()
        });
        let style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd =
            CreateWindowExW(style, class, w!("Мистер Курамыч"), WS_POPUP, 0, 0, 1, 1, HWND::default(), HMENU::default(), HINSTANCE::default(), None)?;

        if settings::autostart() {
            settings::set_autostart(true); // the exe may have been moved or renamed
        }
        let saved = settings::load();
        let first_run = saved.is_none();
        if first_run {
            settings::set_autostart(true); // nobody would remember to start it every morning
        }
        notices::keep_off();
        let settings = saved.unwrap_or_default();
        let mut app = App::new(hwnd, settings)?;
        Source::ALL.into_iter().for_each(|s| app.start(s));
        APP.with(|a| *a.borrow_mut() = Some(app));
        update_pages();
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if first_run {
            open_settings(hwnd, false);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {
            if wizard::window().is_some_and(|d| IsDialogMessageW(d, &msg).as_bool()) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    web::close();
    log("exit");
    crash::leave()
}

/// The only way out: the menu, Alt+F4 and the task manager all come here.
fn close() {
    crash::closing();
    unsafe { PostQuitMessage(0) };
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map_or("", String::as_str);
    let ok = |done: bool| if done { Ok(()) } else { Err(Error::from(E_FAIL)) };
    if arg(0) == "--guard" {
        return crash::guard(arg(1).parse().unwrap_or(0));
    }
    if arg(0) == "--trial" {
        return update::trial(arg(1).parse().unwrap_or(0), arg(2).as_ref(), arg(3));
    }
    crash::listen();
    if arg(0) == "--check" {
        std::process::exit(if update::probe() { update::SOUND } else { 1 });
    }
    let result = match arg(0) {
        // Run with administrator rights by the settings window.
        "--restore" => ok(notices::free_browsers()),
        // For developers: pictures of the cat and of the settings window.
        "--render" => render::scenes(arg(1), arg(2).parse().unwrap_or(1.0)),
        "--render-motion" => render::motion(arg(1), arg(2).parse().unwrap_or(1.0)),
        "--render-fury" => render::fury(arg(1), arg(2).parse().unwrap_or(1.0)),
        "--render-icon" => render::icon(arg(1)),
        "--render-setup" => render::setup(arg(1), arg(2).parse().unwrap_or(1.0)),
        _ => run().inspect_err(|e| {
            log(&format!("not started: {e}"));
            // Nobody has to answer for a new version on trial: the old one comes back by itself.
            if !update::on_trial() {
                report::offer("Я не смог запуститься.");
            }
        }),
    };
    if let Err(e) = result {
        log(&format!("stopped: {e}"));
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local!(pub static MOUSE: Cell<(i32, i32)> = const { Cell::new((0, 0)) });

    /// A real window with a real picture, only the mouse is made up.
    fn cat(size: u32, corner: (i32, i32)) -> App {
        let style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let none = (HWND::default(), HMENU::default(), HINSTANCE::default());
        let hwnd = unsafe { CreateWindowExW(style, w!("STATIC"), w!(""), WS_POPUP, 0, 0, 1, 1, none.0, none.1, none.2, None) }.unwrap();
        App::new(hwnd, Settings { size, corner: Some(corner), ..Default::default() }).unwrap()
    }

    fn window(a: &App) -> (i32, i32, i32, i32) {
        let mut r = RECT::default();
        unsafe { GetWindowRect(a.hwnd, &mut r) }.unwrap();
        // The feet of the cat, the room for the button is below them.
        (r.right - r.left, r.bottom - r.top, r.right, r.top + (ROWS * a.painter.scale).round() as i32)
    }

    /// Where the mouse is inside of the window, as messages tell it.
    fn point(a: &App) -> LPARAM {
        let ((x, y), (w, h, right, bottom)) = (MOUSE.get(), window(a));
        let top = bottom - (ROWS * a.painter.scale).round() as i32;
        assert!(h > bottom - top);
        LPARAM(((y - top) << 16 | (x - right + w) & 0xFFFF) as isize)
    }

    fn go(a: &mut App, x: i32, y: i32) {
        MOUSE.set((x, y));
        a.drag();
    }

    #[test]
    fn he_is_carried_by_the_scruff_and_put_down() {
        let (l, t, ..) = desktop();
        let at = |x: i32, y: i32| (l + x, t + y);
        let mut a = cat(100, at(600, 650));
        let before = window(&a);
        MOUSE.set(at(560, 620));
        a.press(point(&a));
        assert!(a.press.as_ref().is_some_and(|p| p.hit == Hit::Cat));
        go(&mut a, l + 562, t + 621);
        assert!(window(&a) == before && a.stage.pose != Pose::Held, "a click is not a drag");
        for i in 0..20 {
            go(&mut a, l + 560 - i * 10, t + 620 - i * 10);
        }
        assert_eq!(a.stage.pose, Pose::Held);
        let s = a.painter.scale;
        let scruff = (a.corner.0 as f32 - 66.0 * s, a.corner.1 as f32 - 114.0 * s);
        let mouse = MOUSE.get();
        assert!((scruff.0 - mouse.0 as f32).abs() <= 1.0 && (scruff.1 - mouse.1 as f32).abs() <= 1.0, "{scruff:?} {mouse:?}");
        assert_eq!((window(&a).2, window(&a).3), a.corner, "the window is where he thinks it is");
        assert!(a.release(point(&a)).is_none());
        assert!(a.stage.pose == Pose::Sleep && a.press.is_none() && a.settings.corner == Some(a.corner));
        let there = a.corner;
        go(&mut a, l + 300, t + 300);
        assert_eq!(a.corner, there, "he does not follow a mouse that let him go");
    }

    #[test]
    fn a_new_size_keeps_him_in_his_corner() {
        let (l, t, ..) = desktop();
        let mut a = cat(100, (l + 700, t + 700));
        let usual = window(&a);
        assert_eq!((usual.2, usual.3), (l + 700, t + 700));
        for size in [75, 125, 200, 100] {
            a.settings.size = size;
            a.resize();
            let (now, k) = (window(&a), fitting(size, scale_of_screen(), room(a.corner)) as f32 / 100.0);
            assert_eq!((now.2, now.3), (l + 700, t + 700));
            assert!((now.0 as f32 - usual.0 as f32 * k).abs() <= 1.0 && (now.1 as f32 - usual.1 as f32 * k).abs() <= 1.5, "{size}: {now:?}");
            assert!(now.1 as f32 - 33.0 * a.painter.scale <= (room(a.corner) as f32).max(ROWS), "all rows fit the screen");
        }
    }

    #[test]
    fn the_button_appears_under_him_and_goes() {
        let (l, ..) = desktop();
        let low = work_area((l + 700, 100)).1;
        let mut a = cat(100, (l + 700, low - 2));
        let usual = window(&a);
        a.offer = Offer::Update(update::Release::sample([99, 0, 0]));
        a.tick();
        let up = window(&a);
        assert!(up.3 + (32.0 * a.painter.scale) as i32 <= low && up.3 < usual.3, "{up:?} above {low}");
        MOUSE.set((up.2 - 60, up.3 + 15));
        a.press(point(&a));
        assert!(a.press.as_ref().is_some_and(|p| p.hit == Hit::Update));
        a.press = None;
        a.offer = Offer::ByHand;
        assert!(matches!(a.update(), Some(Click::Open(page, None)) if page == update::PAGE));
        a.offer = Offer::Busy;
        assert!(a.update().is_none() && matches!(a.offer, Offer::Busy), "a second click changes nothing");
        a.steps_in.send(update::Step::Checked(None)).unwrap();
        a.take_events();
        assert!(matches!(a.offer, Offer::Busy), "an answer that comes too late");
        a.steps_in.send(update::Step::Failed("test".into())).unwrap();
        assert!(!a.take_events().leave && matches!(a.offer, Offer::ByHand));
        a.steps_in.send(update::Step::Checked(None)).unwrap();
        a.take_events();
        a.tick();
        assert_eq!((window(&a), a.corner), (usual, (l + 700, low - 2)), "he sits down again");
        a.steps_in.send(update::Step::Ready).unwrap();
        assert!(a.take_events().leave);
    }
}
