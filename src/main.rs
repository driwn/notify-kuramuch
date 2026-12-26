//! Mister Kuramych: a cat that stays above all windows and shows messages nobody has answered yet.
#![windows_subsystem = "windows"]

mod browser;
mod community;
mod dialog;
mod http;
mod inbox;
mod layout;
#[cfg(test)]
mod leak;
mod mail;
mod paint;
mod registry;
mod render;
mod secrets;
mod settings;
mod stage;
mod text;
mod toasts;
mod worker;

use inbox::{Inbox, Source};
use layout::{clamp_corner, Hit, CAT_H, CAT_W};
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
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Diagnostics::Debug::MessageBeep, Threading::CreateMutexW},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, Shell::ShellExecuteW, WindowsAndMessaging::*},
    },
};
use worker::{Event, Order};

const WM_EVENT: u32 = WM_APP + 1;
const DRAG_FROM: i32 = 4;
const HAPPY: Duration = Duration::from_secs(4);
/// Without smooth motion everything arrives in one step.
const STEP: f32 = 5.0;

struct Press {
    hit: Hit,
    cursor: (i32, i32),
    corner: (i32, i32),
    moved: bool,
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
    notes: [Option<String>; 3],
    workers: [Option<Sender<Order>>; 3],
    /// Events of threads started with older settings are ignored.
    generation: u32,
    events_in: Sender<(u32, Source, Event)>,
    events: Receiver<(u32, Source, Event)>,
    dismissed: String,
    happy_until: Option<Instant>,
    last_tick: Instant,
    last_full: Option<Instant>,
    last_second: Instant,
    pause: u32,
    /// How long drawing one frame takes, averaged.
    frame_ms: f32,
}

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

/// Skips the call when the app is already borrowed: Windows may re-enter the window procedure.
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

impl App {
    /// Starts watching with the current settings. Dropped senders make old threads finish.
    fn start(&mut self) {
        self.generation += 1;
        self.workers = [None, None, None];
        self.notes = [None, None, None];
        for source in Source::ALL {
            self.inbox.forget(source);
            let (orders, inbound) = channel();
            let (out, generation, window) = (self.events_in.clone(), self.generation, self.hwnd.0 as isize);
            let emit = move |event| {
                if out.send((generation, source, event)).is_ok() {
                    let _ = unsafe { PostMessageW(HWND(window as *mut c_void), WM_EVENT, WPARAM(0), LPARAM(0)) };
                }
            };
            let s = &self.settings;
            match source {
                Source::Personal if s.personal => {
                    let browser = browser::by_id(&s.browser);
                    std::thread::spawn(move || toasts::watch(browser, inbound, emit));
                }
                Source::Community if s.community.is_some() => {
                    let account = s.community.clone();
                    std::thread::spawn(move || account.map(|a| community::watch(a, inbound, emit)));
                }
                Source::Mail if s.mail.is_some() => {
                    let account = s.mail.clone();
                    std::thread::spawn(move || account.map(|a| mail::watch(a, inbound, emit)));
                }
                _ => continue,
            }
            self.workers[source as usize] = Some(orders);
        }
    }

    fn take_events(&mut self) {
        while let Ok((generation, source, event)) = self.events.try_recv() {
            if generation != self.generation {
                continue;
            }
            match event {
                Event::Card(card) => {
                    self.inbox.add(card);
                    dialog::caught();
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
                        *place = note;
                    }
                }
            }
        }
        self.ring();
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

    fn note(&self) -> Option<String> {
        let mut lines: Vec<String> =
            self.notes.iter().flatten().map(|n| n.chars().take(1).flat_map(char::to_uppercase).chain(n.chars().skip(1)).collect()).collect();
        if lines.len() > 2 {
            lines.truncate(1);
            lines.push("И ещё два источника не вижу".into());
        }
        (!lines.is_empty()).then(|| lines.join("\n"))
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
        let pose = self.inbox.pose(now, note.is_some(), happy);
        let dt = if self.settings.smooth { dt.min(0.1) } else { STEP };
        self.stage.advance(dt, &self.inbox.cards, note.as_deref(), pose);

        // Minutes on the cards change by themselves, so they are redrawn from time to time.
        let full = self.stage.rows_moving
            || !self.settings.smooth
            || self.last_full.is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_secs(5));
        if full {
            self.last_full = Some(now);
        }
        if let Err(e) = self.painter.paint(&self.stage, now, !full).and_then(|_| self.show(!full)) {
            log(&format!("draw: {e}"));
            self.last_full = None;
        }
        self.frame_ms += (now.elapsed().as_secs_f32() * 1000.0 - self.frame_ms) * 0.05;
        let pause = if self.settings.smooth { self.stage.pause(self.frame_ms) } else { 1000 };

        if pause != self.pause {
            self.pause = pause;
            unsafe { SetTimer(self.hwnd, 1, pause, None) };
        }
    }

    fn every_second(&mut self, now: Instant) {
        self.ring();
        // Other topmost windows may have covered the cat.
        let _ = unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        let tell = self.settings.community.as_ref().is_some_and(|c| c.owner != 0);
        if let (true, Some(orders)) = (tell, &self.workers[Source::Community as usize]) {
            if let Some(text) = self.inbox.alert(now, &self.settings.point) {
                let _ = orders.send(Order::Alert(text));
            }
        }
    }

    /// Hands the picture to Windows; only the changed part when just the cat has moved.
    fn show(&self, cat_only: bool) -> Result<()> {
        let size = SIZE { cx: self.painter.size.0, cy: self.painter.size.1 };
        let pos = POINT { x: self.corner.0 - size.cx, y: self.corner.1 - size.cy };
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

    fn hit(&self, lp: LPARAM) -> Hit {
        let x = (lp.0 & 0xFFFF) as i16 as f32 / self.painter.scale;
        let y = (lp.0 >> 16 & 0xFFFF) as i16 as f32 / self.painter.scale;
        layout::layout(self.inbox.cards.len(), self.notes.iter().any(Option::is_some)).hit(x, y)
    }

    fn press(&mut self, lp: LPARAM) {
        self.press = Some(Press { hit: self.hit(lp), cursor: cursor(), corner: self.corner, moved: false });
        unsafe { SetCapture(self.hwnd) };
    }

    fn drag(&mut self) {
        let Some(p) = self.press.as_mut().filter(|p| p.hit == Hit::Cat) else { return };
        let now = cursor();
        let (dx, dy) = (now.0 - p.cursor.0, now.1 - p.cursor.1);
        p.moved |= dx.abs().max(dy.abs()) > DRAG_FROM;
        if p.moved {
            let corner = (p.corner.0 + dx, p.corner.1 + dy);
            self.place(corner);
        }
    }

    fn place(&mut self, corner: (i32, i32)) {
        let s = self.painter.scale;
        self.corner = clamp_corner(corner, desktop(), ((CAT_W * s) as i32, (CAT_H * s) as i32));
        if let Err(e) = self.show(false) {
            log(&format!("move: {e}"));
        }
    }

    /// Returns the page to open.
    fn release(&mut self, lp: LPARAM) -> Option<String> {
        let p = self.press.take()?;
        if p.moved {
            self.settings.corner = Some(self.corner);
            settings::save(&self.settings);
            return None;
        }
        let (index, open) = match self.hit(lp) {
            hit if hit != p.hit => return None,
            Hit::Close(i) => (i, false),
            Hit::Card(i) => (i, true),
            _ => return None,
        };
        let card = self.inbox.cards.get(index)?;
        let (key, url) = (card.key, card.url.clone());
        // Personal messages leave on click like on a phone. The others leave by themselves once answered.
        if !open || key.source == Source::Personal {
            self.inbox.dismiss(key);
            if let Some(orders) = &self.workers[key.source as usize] {
                let _ = orders.send(Order::Dismiss(key));
            }
            self.after_change(true);
        }
        open.then_some(url)
    }

    fn apply(&mut self, new: Settings) {
        self.settings = Settings { corner: self.settings.corner, sound: self.settings.sound, smooth: self.settings.smooth, ..new };
        settings::save(&self.settings);
        self.start();
    }
}

fn cursor() -> (i32, i32) {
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

fn default_corner() -> (i32, i32) {
    let mut r = RECT::default();
    let found = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    if found.is_ok() {
        (r.right - 16, r.bottom - 4)
    } else {
        (800, 600)
    }
}

fn open_settings(hwnd: HWND) {
    if let Some(s) = with_app(|a| a.settings.clone()) {
        if let Err(e) = dialog::open(hwnd, s) {
            log(&format!("settings window: {e}"));
        }
    }
}

/// The menu runs its own message loop, so the app must not be borrowed while it is open.
fn menu(hwnd: HWND) -> Result<()> {
    const SETTINGS: usize = 1;
    const SOUND: usize = 2;
    const SMOOTH: usize = 3;
    const AUTOSTART: usize = 4;
    const EXIT: usize = 5;
    let (sound, smooth) = with_app(|a| (a.settings.sound, a.settings.smooth)).unwrap_or((true, true));
    let auto = settings::autostart();
    let mark = |on| if on { MF_STRING | MF_CHECKED } else { MF_STRING };
    let (x, y) = cursor();
    let chosen = unsafe {
        let m = CreatePopupMenu()?;
        AppendMenuW(m, MF_STRING | MF_GRAYED, 0, w!("Мистер Курамыч"))?;
        AppendMenuW(m, MF_SEPARATOR, 0, PCWSTR::null())?;
        AppendMenuW(m, MF_STRING, SETTINGS, w!("Настройки…"))?;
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
        SETTINGS => open_settings(hwnd),
        SOUND | SMOOTH => {
            with_app(|a| {
                let flag = if chosen == SOUND { &mut a.settings.sound } else { &mut a.settings.smooth };
                *flag = !*flag;
                settings::save(&a.settings);
            });
        }
        AUTOSTART => settings::set_autostart(!auto),
        EXIT => unsafe { PostQuitMessage(0) },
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
            with_app(App::take_events);
        }
        dialog::WM_SETTINGS => {
            let new = *unsafe { Box::from_raw(lp.0 as *mut Settings) };
            with_app(|a| a.apply(new));
        }
        WM_LBUTTONDOWN => {
            with_app(|a| a.press(lp));
        }
        WM_MOUSEMOVE => {
            with_app(App::drag);
        }
        WM_LBUTTONUP => {
            let url = with_app(|a| a.release(lp)).flatten();
            unsafe {
                let _ = ReleaseCapture();
                if let Some(url) = url {
                    ShellExecuteW(hwnd, w!("open"), &HSTRING::from(url), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
                }
            }
        }
        WM_RBUTTONUP => {
            if let Err(e) = menu(hwnd) {
                log(&format!("menu: {e}"));
            }
        }
        WM_DISPLAYCHANGE => {
            with_app(|a| a.place(a.corner));
        }
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

fn run() -> Result<()> {
    unsafe {
        let _single = CreateMutexW(None, true, w!("KotikNotifier"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_SYSTEM_AWARE);
        let class = w!("Kotik");
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: class,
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
        let settings = saved.unwrap_or_default();
        let (events_in, events) = channel();
        let now = Instant::now();
        let mut app = App {
            hwnd,
            painter: Painter::new(GetDpiForSystem() as f32 / 96.0)?,
            stage: Stage::default(),
            corner: settings.corner.unwrap_or_else(default_corner),
            settings,
            inbox: Inbox::default(),
            press: None,
            notes: [None, None, None],
            workers: [None, None, None],
            generation: 0,
            events_in,
            events,
            dismissed: settings::load_dismissed(),
            happy_until: None,
            last_tick: now,
            last_full: None,
            last_second: now,
            pause: 0,
            frame_ms: 0.0,
        };
        app.inbox.load_dismissed(&app.dismissed);
        app.tick();
        app.place(app.corner);
        app.start();
        APP.with(|a| *a.borrow_mut() = Some(app));
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        if first_run {
            open_settings(hwnd);
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, HWND::default(), 0, 0).0 > 0 {
            if dialog::window().is_some_and(|d| IsDialogMessageW(d, &msg).as_bool()) {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

fn main() {
    std::panic::set_hook(Box::new(|info| log(&format!("panic: {info}"))));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map_or("", String::as_str);
    let ok = |done: bool| if done { Ok(()) } else { Err(Error::from(E_FAIL)) };
    let result = match arg(0) {
        // Run with administrator rights by the settings window.
        "--allow-vk" => ok(browser::by_id(arg(1)).allow_only_vk()),
        "--restore" => ok(browser::by_id(arg(1)).restore()),
        // For developers: pictures of the cat and of the settings window.
        "--render" => render::scenes(arg(1), arg(2).parse().unwrap_or(1.0)),
        "--render-motion" => render::motion(arg(1), arg(2).parse().unwrap_or(1.0)),
        "--render-fury" => render::fury(arg(1), arg(2).parse().unwrap_or(1.0)),
        "--render-settings" => render::settings_window(arg(1)),
        _ => run(),
    };
    if let Err(e) = result {
        log(&format!("stopped: {e}"));
        std::process::exit(1);
    }
}
