//! The setup window: leads by the hand through the pages, checks every login at once and saves it.
use crate::{
    browser,
    canvas::Canvas,
    community, guide,
    inbox::{Pose, Source},
    layout::Rect,
    mail,
    pages::{self, Act, Face, Field, Fonts, Item, Page, Touch, View},
    settings::{self, Settings},
    stage::Stage,
    text::unix_now,
    worker::Res,
};
use std::{
    cell::RefCell,
    ffi::c_void,
    mem::size_of,
    time::{Duration, Instant},
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::Threading::*,
        UI::{Controls::*, HiDpi::GetDpiForSystem, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};

/// Sent to the cat's window with a boxed Settings in lParam.
pub const WM_SETTINGS: u32 = WM_APP + 2;
/// Sent to this window by its background threads with a boxed Outcome in lParam.
const WM_OUTCOME: u32 = WM_APP + 3;
/// Controls are numbered from here by their place in the list of items.
const FIRST: usize = 100;
const ENTER: usize = 1;
const ESCAPE: usize = 2;
const EN_SETFOCUS: usize = 0x100;
const EN_KILLFOCUS: usize = 0x200;

struct Wizard {
    hwnd: HWND,
    owner: HWND,
    s: Settings,
    page: Page,
    canvas: Canvas,
    fonts: Fonts,
    edit_font: HFONT,
    stage: Stage,
    items: Vec<Item>,
    /// Place in `items` and the window over it.
    controls: Vec<(usize, HWND)>,
    typed: [String; 6],
    notes: [Option<String>; 3],
    browsers: Vec<usize>,
    speech: String,
    mood: Pose,
    mood_until: Option<Instant>,
    busy: bool,
    /// Since when the test message to a personal page is awaited.
    testing: Option<Instant>,
    hover: Option<usize>,
    focus: Option<Field>,
    last_tick: Instant,
}

/// What a background check has found: the words of the cat and what to change in the settings.
type Change = Box<dyn FnOnce(&mut Settings) + Send>;
struct Outcome {
    speech: String,
    good: bool,
    change: Option<Change>,
}

impl Outcome {
    fn good(speech: impl Into<String>, change: Option<Change>) -> Self {
        Self { speech: speech.into(), good: true, change }
    }

    fn bad(speech: impl Into<String>) -> Self {
        Self { speech: speech.into(), good: false, change: None }
    }
}

thread_local!(static WIZARD: RefCell<Option<Wizard>> = const { RefCell::new(None) });

/// Skips the call when the window is already borrowed: controls talk to their parent at any time.
fn with<R>(f: impl FnOnce(&mut Wizard) -> R) -> Option<R> {
    WIZARD.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.as_mut().map(f)))
}

pub fn window() -> Option<HWND> {
    with(|w| w.hwnd)
}

/// A personal message has arrived: if the user was testing the setup, it works. Older messages may
/// come again when the watching starts anew, they prove nothing.
pub fn caught(at: Instant) {
    let fresh = |start: Instant| at + Duration::from_secs(2) >= start;
    if with(|w| w.testing.take_if(|start| fresh(*start)).is_some()) == Some(true) {
        apply(|s| s.proven = true);
        say("Поймал! Личка VK работает. Нажмите «Дальше».", Pose::Happy);
        rebuild();
    }
}

/// The cat has learned whether a source can be seen.
pub fn note(source: Source, note: Option<String>) {
    let shown = with(|w| {
        w.notes[source as usize] = note;
        w.page == Page::Done
    });
    if shown == Some(true) {
        rebuild();
    }
}

/// These two can also be changed in the menu.
pub fn sync(sound: bool, smooth: bool) {
    let shown = with(|w| {
        (w.s.sound, w.s.smooth) = (sound, smooth);
        w.page == Page::Done
    });
    if shown == Some(true) {
        rebuild();
    }
}

fn say(speech: &str, mood: Pose) {
    with(|w| w.speak(speech, mood));
    refresh();
}

fn refresh() {
    if let Some(hwnd) = with(|w| w.paint().map(|_| w.hwnd).ok()).flatten() {
        let _ = unsafe { RedrawWindow(hwnd, None, HRGN::default(), RDW_INVALIDATE | RDW_ALLCHILDREN) };
    }
}

impl Wizard {
    fn speak(&mut self, speech: &str, mood: Pose) {
        self.speech = speech.into();
        self.mood = mood;
        self.mood_until = (mood == Pose::Happy).then(|| Instant::now() + Duration::from_secs(6));
    }

    /// Hands what the pages depend on to `f`, along with the parts that draw.
    fn view<R>(&self, f: impl FnOnce(&View) -> R) -> R {
        f(&View {
            s: &self.s,
            notes: &self.notes,
            browsers: &self.browsers,
            autostart: settings::autostart(),
            typed: &self.typed,
            speech: &self.speech,
            busy: self.busy,
        })
    }

    fn paint(&self) -> Result<()> {
        self.view(|v| self.canvas.draw(None, || pages::paint(&self.canvas, &self.fonts, &self.items, v, &self.stage, self.focus)))
    }

    fn pixels(&self, r: &Rect) -> RECT {
        let k = self.canvas.scale;
        RECT {
            left: (r.x * k).round() as i32,
            top: (r.y * k).round() as i32,
            right: ((r.x + r.w) * k).round() as i32,
            bottom: ((r.y + r.h) * k).round() as i32,
        }
    }

    /// Copies a part of the picture to a window.
    fn copy(&self, to: HDC, at: (i32, i32), r: &RECT) {
        let _ = unsafe { BitBlt(to, at.0, at.1, r.right - r.left, r.bottom - r.top, self.canvas.dc, r.left, r.top, SRCCOPY) };
    }

    fn read_fields(&mut self) {
        for (i, hwnd) in &self.controls {
            if let Item::Edit(_, field, _) = &self.items[*i] {
                let mut buf = [0u16; 1024];
                let n = unsafe { GetWindowTextW(*hwnd, &mut buf) }.max(0) as usize;
                self.typed[*field as usize] = String::from_utf16_lossy(&buf[..n]).trim().to_owned();
            }
        }
    }

    fn field(&self, f: Field) -> String {
        self.typed[f as usize].clone()
    }

    fn draw_button(&self, d: &DRAWITEMSTRUCT) {
        let index = (d.CtlID as usize).wrapping_sub(FIRST);
        let Some(Item::Button(r, label, act, face)) = self.items.get(index) else { return };
        let state = |flag: ODS_FLAGS| d.itemState.0 & flag.0 != 0;
        let touch = Touch {
            hover: self.hover == Some(index),
            pressed: state(ODS_SELECTED),
            focus: state(ODS_FOCUS) && !state(ODS_NOFOCUSRECT),
            off: self.busy && !matches!(act, Act::Go(_)),
        };
        if self.canvas.draw(Some(*r), || pages::button(&self.canvas, &self.fonts, r, label, *face, touch)).is_ok() {
            self.copy(d.hDC, (0, 0), &self.pixels(r));
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let dt = now.saturating_duration_since(self.last_tick).as_secs_f32().min(0.1);
        self.last_tick = now;
        if self.mood_until.is_some_and(|t| now >= t) {
            (self.mood, self.mood_until) = (Pose::Awake, None);
        }
        let mood = if self.busy || self.testing.is_some() { Pose::Nervous } else { self.mood };
        self.stage.advance(dt, &[], None, mood);
        if self.canvas.draw(Some(pages::CAT_PLACE), || pages::cat(&self.canvas, &self.stage)).is_ok() {
            let r = self.pixels(&pages::CAT_PLACE);
            unsafe {
                let dc = GetDC(self.hwnd);
                self.copy(dc, (r.left, r.top), &r);
                ReleaseDC(self.hwnd, dc);
            }
        }
        let mut p = POINT::default();
        let under = unsafe { GetCursorPos(&mut p).map(|_| WindowFromPoint(p)) }.unwrap_or_default();
        let hover = self.controls.iter().find(|(_, h)| *h == under).map(|(i, _)| *i);
        if hover != self.hover {
            for i in [self.hover, hover].into_iter().flatten() {
                if let Some((_, h)) = self.controls.iter().find(|(k, _)| *k == i) {
                    let _ = unsafe { InvalidateRect(*h, None, false) };
                }
            }
            self.hover = hover;
        }
    }
}

/// Makes the controls of the page anew. Nothing is borrowed while windows are created and destroyed.
fn rebuild() {
    let Some((hwnd, old)) = with(|w| {
        w.read_fields();
        (w.hwnd, std::mem::take(&mut w.controls))
    }) else {
        return;
    };
    let focused = old.iter().find(|(_, h)| *h == unsafe { GetFocus() }).map(|(i, _)| *i);
    for (_, h) in old {
        let _ = unsafe { DestroyWindow(h) };
    }
    type Plan = (usize, RECT, Option<(bool, String, &'static str)>, String);
    let Some((font, plan)) = with(|w| {
        w.items = w.view(|v| pages::build(w.page, v, &w.canvas, &w.fonts));
        (w.hover, w.focus) = (None, None);
        let inside = |r: &Rect| Rect { x: r.x + 10.0, y: r.y + 7.0, w: r.w - 20.0, h: r.h - 14.0 };
        let plan: Vec<Plan> = w
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| match item {
                Item::Button(r, label, ..) => Some((i, w.pixels(r), None, label.clone())),
                Item::Edit(r, f, hint) => {
                    let secret = matches!(f, Field::MailPassword | Field::Key);
                    Some((i, w.pixels(&inside(r)), Some((secret, w.field(*f), *hint)), String::new()))
                }
                _ => None,
            })
            .collect();
        (w.edit_font, plan)
    }) else {
        return;
    };
    let mut controls = Vec::new();
    for (i, r, edit, label) in plan {
        let (class, style, text) = match &edit {
            Some((secret, text, _)) => (w!("EDIT"), ES_AUTOHSCROLL | if *secret { ES_PASSWORD } else { 0 }, text),
            None => (w!("BUTTON"), BS_OWNERDRAW, &label),
        };
        let style = WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(style as u32);
        let (w, h, id) = (r.right - r.left, r.bottom - r.top, HMENU((FIRST + i) as *mut c_void));
        let made = unsafe {
            CreateWindowExW(WINDOW_EX_STYLE(0), class, &HSTRING::from(text), style, r.left, r.top, w, h, hwnd, id, HINSTANCE::default(), None)
        };
        let Ok(c) = made else { continue };
        if let Some((_, _, hint)) = edit {
            let hint = HSTRING::from(hint);
            unsafe {
                SendMessageW(c, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(0));
                SendMessageW(c, EM_SETCUEBANNER, WPARAM(1), LPARAM(hint.as_ptr() as isize));
            }
        }
        if focused == Some(i) {
            let _ = unsafe { SetFocus(c) };
        }
        controls.push((i, c));
    }
    with(|w| w.controls = controls);
    refresh();
}

/// Old PCs have low screens: at 125% the buttons at the bottom would end up behind the taskbar.
fn fitting_scale(wanted: f32, w: i32, h: i32) -> f32 {
    // The canvas rounds its size up, hence one pixel to spare.
    let fit = |space: i32, size: f32| (space - 1) as f32 / size;
    wanted.min(fit(w, pages::WIDTH)).min(fit(h, pages::HEIGHT)).max(0.5)
}

/// Opens the window, or brings the open one to the front.
pub fn open(owner: HWND, s: Settings, notes: [Option<String>; 3]) -> Result<HWND> {
    if let Some(hwnd) = window() {
        let _ = unsafe { SetForegroundWindow(hwnd) };
        return Ok(hwnd);
    }
    unsafe {
        let class = w!("KuramychSetup");
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: class,
            hIcon: crate::app_icon(),
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW)?,
            ..Default::default()
        });
        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let mut frame = RECT::default();
        AdjustWindowRectEx(&mut frame, style, false, WS_EX_CONTROLPARENT)?;
        let (frame_w, frame_h) = (frame.right - frame.left, frame.bottom - frame.top);
        let mut area = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut area as *mut _ as *mut c_void), Default::default())?;
        let (area_w, area_h) = (area.right - area.left, area.bottom - area.top);
        let scale = fitting_scale(GetDpiForSystem() as f32 / 96.0, area_w - frame_w, area_h - frame_h);
        let canvas = Canvas::new(pages::WIDTH, pages::HEIGHT, scale)?;
        let (w, h) = (canvas.size.0 + frame_w, canvas.size.1 + frame_h);
        let (x, y) = (area.left + (area_w - w) / 2, area.top + (area_h - h) / 2);
        let title = w!("Мистер Курамыч: настройка");
        let none = (HWND::default(), HMENU::default(), HINSTANCE::default());
        let hwnd = CreateWindowExW(WS_EX_CONTROLPARENT, class, title, style, x, y, w, h, none.0, none.1, none.2, None)?;

        let empty = s.point.is_empty() && s.mail.is_none() && s.community.is_none();
        let page = if empty { Page::Start } else { Page::Done };
        let mut typed: [String; 6] = Default::default();
        typed[Field::Point as usize] = s.point.clone();
        typed[Field::Owner as usize] = s.owner_page.clone();
        let chosen = browser::ALL.iter().position(|b| b.id == s.browser);
        let mut browsers = browser::installed();
        browsers.extend(chosen.filter(|c| !browsers.contains(c)));
        let wizard = Wizard {
            hwnd,
            owner,
            s,
            page,
            fonts: Fonts::new(&canvas)?,
            edit_font: CreateFontW(-(14.0 * canvas.scale).round() as i32, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w!("Segoe UI")),
            canvas,
            stage: Stage::default(),
            items: Vec::new(),
            controls: Vec::new(),
            typed,
            notes,
            browsers,
            speech: String::new(),
            mood: Pose::Awake,
            mood_until: None,
            busy: false,
            testing: None,
            hover: None,
            focus: None,
            last_tick: Instant::now(),
        };
        WIZARD.with(|w| *w.borrow_mut() = Some(wizard));
        with(|w| w.speak(page.hint(&w.s), Pose::Awake));
        rebuild();
        SetTimer(hwnd, 1, 31, None);
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        Ok(hwnd)
    }
}

/// Runs slow work outside the window's thread and brings the outcome back.
fn work(speech: &str, f: impl FnOnce() -> Outcome + Send + 'static) {
    let Some(hwnd) = with(|w| {
        w.busy = true;
        w.testing = None;
        w.hwnd.0 as isize
    }) else {
        return;
    };
    say(speech, Pose::Nervous);
    std::thread::spawn(move || {
        let outcome = Box::into_raw(Box::new(f()));
        unsafe {
            if PostMessageW(HWND(hwnd as *mut c_void), WM_OUTCOME, WPARAM(0), LPARAM(outcome as isize)).is_err() {
                drop(Box::from_raw(outcome));
            }
        }
    });
}

/// Changes the settings here and in the cat, which saves them.
fn apply(change: impl FnOnce(&mut Settings)) {
    with(|w| {
        let before = w.s.clone();
        change(&mut w.s);
        if w.s != before && !w.owner.is_invalid() {
            let boxed = Box::into_raw(Box::new(w.s.clone()));
            unsafe {
                if PostMessageW(w.owner, WM_SETTINGS, WPARAM(0), LPARAM(boxed as isize)).is_err() {
                    drop(Box::from_raw(boxed));
                }
            }
        }
    });
}

fn finish(outcome: Outcome) {
    with(|w| w.busy = false);
    if let Some(change) = outcome.change {
        apply(change);
    }
    say(&outcome.speech, if outcome.good { Pose::Happy } else { Pose::Blind });
    rebuild();
}

/// The name of the shop is saved without a button of its own.
fn save_point() {
    with(Wizard::read_fields);
    let point = with(|w| w.field(Field::Point)).unwrap_or_default();
    apply(|s| s.point = point);
}

fn go(page: Page) {
    save_point();
    with(|w| {
        w.page = page;
        w.testing = None;
        if !w.busy {
            w.speak(page.hint(&w.s), Pose::Awake);
        }
    });
    rebuild();
}

fn ask(text: &str) -> bool {
    let hwnd = window().unwrap_or_default();
    unsafe { MessageBoxW(hwnd, &HSTRING::from(text), w!("Мистер Курамыч"), MB_YESNO | MB_ICONQUESTION) == IDYES }
}

/// The part of a VK link after the last slash, only with characters that names have.
fn page_name(link: &str) -> String {
    let last = link.trim().trim_end_matches('/').rsplit('/').next().unwrap_or("");
    last.split(['?', '#']).next().unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || "_.-".contains(*c)).collect()
}

fn connect_mail(a: mail::Account) -> Outcome {
    match mail::check(&a) {
        Ok(()) => Outcome::good("Почта подключена, теперь слежу и за ней! Нажмите «Дальше».", Some(Box::new(|s| s.mail = Some(a)))),
        Err(e) if e.is_refusal() => {
            Outcome::bad("Mail.ru не пустил. Проверьте адрес. Пароль нужен тот, что создан для кота, с «Полным доступом к Почте», а не обычный.")
        }
        Err(e) => Outcome::bad(format!("Не получилось: {}. Проверьте интернет и попробуйте ещё раз.", e.text)),
    }
}

fn connect_community(token: String) -> Outcome {
    match community::check(&community::Online(&token)) {
        Ok((group, name)) => {
            let speech = format!("Подключил сообщество «{name}»! Нажмите «Дальше».");
            let account = community::Account { token, group, name, owner: 0, since: unix_now() };
            Outcome::good(speech, Some(Box::new(|s| s.community = Some(account))))
        }
        Err(e) if e.is_refusal() => {
            Outcome::bad(format!("Не подошло: {}. Скопируйте ключ целиком или создайте новый с галочкой про сообщения.", e.text))
        }
        Err(e) => Outcome::bad(format!("Не получилось: {}. Проверьте интернет и попробуйте ещё раз.", e.text)),
    }
}

fn connect_owner(token: String, page: String) -> Outcome {
    let api = community::Online(&token);
    let hello = "Мистер Курамыч подключён. Напишу сюда, если заказчику долго не отвечают.";
    let greeted: Res<i64> = community::owner_id(&api, &page_name(&page)).and_then(|id| community::alert(&api, id, unix_now(), hello).map(|_| id));
    match greeted {
        Ok(id) => {
            let change = move |s: &mut Settings| {
                s.owner_page = page;
                if let Some(c) = &mut s.community {
                    c.owner = id;
                }
            };
            Outcome::good("Отправил владельцу первое сообщение. Проверьте, что оно пришло, и нажмите «Дальше».", Some(Box::new(change)))
        }
        Err(e) if e.is_refusal() => {
            Outcome::bad("VK пока не разрешает. Пусть владелец сам напишет сообществу любое слово, потом нажмите кнопку ещё раз.")
        }
        Err(e) => Outcome::bad(format!("Не получилось: {}.", e.text)),
    }
}

/// Runs this program again as administrator with one argument. False when refused or failed.
fn elevated(arguments: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let (exe, arguments) = (HSTRING::from(exe.as_os_str()), HSTRING::from(arguments));
    unsafe {
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(exe.as_ptr()),
            lpParameters: PCWSTR(arguments.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        if ShellExecuteExW(&mut info).is_err() || info.hProcess.is_invalid() {
            return false;
        }
        WaitForSingleObject(info.hProcess, 60_000);
        let mut code = 1;
        let _ = GetExitCodeProcess(info.hProcess, &mut code);
        let _ = CloseHandle(info.hProcess);
        code == 0
    }
}

fn act(act: Act) {
    with(Wizard::read_fields);
    let Some((s, typed)) = with(|w| (w.s.clone(), w.typed.clone())) else { return };
    let typed = |f: Field| typed[f as usize].clone();
    let b = browser::by_id(&s.browser);
    match act {
        Act::Go(page) => go(page),
        Act::Guide => guide::open(),
        Act::Watch => {
            apply(|s| s.personal = !s.personal);
            rebuild();
        }
        Act::Browser(i) => {
            apply(|s| (s.browser, s.proven) = (browser::ALL[i].id.into(), s.proven && s.browser == browser::ALL[i].id));
            rebuild();
        }
        Act::OpenVkSettings => {
            b.open("https://vk.com/settings?act=notify");
            say("Открыл VK. Найдите там «Личные сообщения» и включите уведомления, потом вернитесь ко мне.", Pose::Awake);
        }
        Act::SetUpBrowser => work("Настраиваю. Windows спросит разрешение, нажмите «Да».", move || {
            b.enable_in_windows();
            if elevated(&format!("--allow-vk {}", b.id)) {
                Outcome::good("Готово! Теперь закройте все окна браузера и откройте VK снова.", None)
            } else {
                Outcome::bad(
                    "Не получилось: Windows не дала прав. Нажмите ещё раз и ответьте «Да», или позовите того, кто знает пароль администратора.",
                )
            }
        }),
        Act::RestoreBrowser => {
            if ask("Вернуть настройки уведомлений браузера как было? Личку VK я после этого могу не увидеть.")
            {
                work("Возвращаю как было. Windows спросит разрешение.", move || {
                    if elevated(&format!("--restore {}", b.id)) {
                        Outcome::good("Вернул настройки браузера как было.", None)
                    } else {
                        Outcome::bad("Не получилось: Windows не дала прав администратора.")
                    }
                });
            }
        }
        Act::OpenVk => b.open("https://vk.com/im"),
        Act::TestPersonal => {
            b.enable_in_windows();
            apply(|s| s.personal = true);
            with(|w| w.testing = Some(Instant::now()));
            say("Жду сообщение в личку… Напишите с другой страницы, не с этой. Обычно я замечаю за пару секунд.", Pose::Nervous);
            rebuild();
        }
        Act::OpenMail => b.open("https://account.mail.ru/user/2-step-auth/passwords/"),
        Act::Paste(field) => {
            let edit = with(|w| w.controls.iter().find(|(i, _)| matches!(&w.items[*i], Item::Edit(_, f, _) if *f == field)).map(|(_, h)| *h));
            if let Some(h) = edit.flatten() {
                unsafe {
                    let _ = SetFocus(h);
                    SendMessageW(h, EM_SETSEL, WPARAM(0), LPARAM(-1));
                    SendMessageW(h, WM_PASTE, WPARAM(0), LPARAM(0));
                }
            }
            with(Wizard::read_fields);
            let empty = with(|w| w.field(field).is_empty()).unwrap_or(true);
            if empty {
                say("Вставлять пока нечего. Сначала скопируйте текст на открытой странице.", Pose::Awake);
            } else {
                say("Вставил. Теперь нажмите кнопку ниже.", Pose::Awake);
            }
        }
        Act::ConnectMail => match (typed(Field::Mail), typed(Field::MailPassword)) {
            (a, _) if !a.contains('@') => say("Впишите адрес почты целиком, например kopi@mail.ru.", Pose::Blind),
            (_, p) if p.is_empty() => say("Не вижу пароля. Скопируйте его на странице Mail.ru и нажмите «Вставить».", Pose::Blind),
            (address, password) => {
                work("Стучусь в почту…", move || connect_mail(mail::Account { address, password, since: unix_now() }))
            }
        },
        Act::DisconnectMail => {
            if ask("Отключить почту? Чтобы подключить её снова, понадобится новый пароль.")
            {
                with(|w| w.typed[Field::MailPassword as usize].clear());
                apply(|s| s.mail = None);
                go(Page::Mail);
            }
        }
        Act::OpenKeys => match page_name(&typed(Field::Group)) {
            n if n.is_empty() => b.open("https://vk.com/groups?tab=admin"),
            n => b.open(&format!("https://vk.com/{n}?act=tokens")),
        },
        Act::ConnectCommunity => match typed(Field::Key) {
            k if k.is_empty() => say("Не вижу ключа. Скопируйте его на странице VK и нажмите «Вставить».", Pose::Blind),
            k => work("Стучусь в сообщество…", move || connect_community(k)),
        },
        Act::DisconnectCommunity => {
            if ask("Отключить сообщество? Владельцу я тоже перестану писать.") {
                with(|w| w.typed[Field::Key as usize].clear());
                apply(|s| (s.community, s.owner_page) = (None, String::new()));
                go(Page::Community);
            }
        }
        Act::OpenChat => match s.community.as_ref().map_or(0, |c| c.group) {
            0 => b.open("https://vk.com/groups?tab=admin"),
            g => b.open(&format!("https://vk.com/write-{g}")),
        },
        Act::ConnectOwner => match (typed(Field::Owner), s.community) {
            (page, _) if page_name(&page).is_empty() => say("Впишите страницу владельца, например vk.com/ivanov.", Pose::Blind),
            (page, Some(c)) => work("Пишу владельцу…", move || connect_owner(c.token, page)),
            _ => go(Page::Community),
        },
        Act::DisconnectOwner => {
            apply(|s| {
                s.owner_page.clear();
                if let Some(c) = &mut s.community {
                    c.owner = 0;
                }
            });
            go(Page::Owner);
        }
        Act::Autostart => {
            settings::set_autostart(!settings::autostart());
            rebuild();
        }
        Act::Sound => {
            apply(|s| s.sound = !s.sound);
            rebuild();
        }
        Act::Smooth => {
            apply(|s| s.smooth = !s.smooth);
            rebuild();
        }
        Act::Close => close(),
    }
}

fn close() {
    save_point();
    if let Some(hwnd) = window() {
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

fn command(wp: WPARAM) {
    let (id, code) = (wp.0 & 0xFFFF, wp.0 >> 16);
    if id == ESCAPE {
        return close();
    }
    let item = with(|w| {
        let main = || w.items.iter().position(|i| matches!(i, Item::Button(_, _, _, Face::Main)));
        let index = if id == ENTER { main() } else { id.checked_sub(FIRST) };
        match index.and_then(|i| w.items.get(i)) {
            Some(Item::Button(_, _, act, _)) if !w.busy || matches!(act, Act::Go(_)) => Some(Ok(*act)),
            Some(Item::Edit(_, field, _)) => Some(Err(*field)),
            _ => None,
        }
    });
    match item.flatten() {
        Some(Ok(a)) if code == BN_CLICKED as usize => act(a),
        Some(Err(field)) if code == EN_SETFOCUS || code == EN_KILLFOCUS => {
            with(|w| {
                w.read_fields();
                w.focus = (code == EN_SETFOCUS).then_some(field);
            });
            refresh();
        }
        _ => {}
    }
}

extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND => command(wp),
        WM_OUTCOME => finish(*unsafe { Box::from_raw(lp.0 as *mut Outcome) }),
        WM_TIMER => {
            with(Wizard::tick);
        }
        WM_DRAWITEM => {
            with(|w| w.draw_button(unsafe { &*(lp.0 as *const DRAWITEMSTRUCT) }));
            return LRESULT(1);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => unsafe {
            let mut p = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut p);
            with(|w| w.copy(dc, (p.rcPaint.left, p.rcPaint.top), &p.rcPaint));
            let _ = EndPaint(hwnd, &p);
        },
        WM_CTLCOLOREDIT => unsafe {
            SetBkColor(HDC(wp.0 as *mut c_void), COLORREF(0xFFFFFF));
            SetTextColor(HDC(wp.0 as *mut c_void), COLORREF(0x24262B));
            return LRESULT(GetStockObject(WHITE_BRUSH).0 as isize);
        },
        WM_SETCURSOR => {
            let over = HWND(wp.0 as *mut c_void);
            let button = with(|w| w.controls.iter().any(|(i, h)| *h == over && matches!(w.items[*i], Item::Button(..)))) == Some(true);
            if button {
                unsafe { SetCursor(LoadCursorW(HINSTANCE::default(), IDC_HAND).unwrap_or_default()) };
                return LRESULT(1);
            }
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        }
        WM_CLOSE => close(),
        WM_DESTROY => {
            if let Some(w) = WIZARD.with(|w| w.borrow_mut().take()) {
                let _ = unsafe { DeleteObject(HGDIOBJ(w.edit_font.0)) };
            }
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

/// Pictures of the pages for the guide and for checks: a name and what is on it.
pub fn pictures(scale: f32) -> Result<Vec<(&'static str, Canvas)>> {
    let account = community::Account { token: String::new(), group: 1, name: "Копицентр на Ленина".into(), owner: 0, since: 0 };
    let new = Settings { point: "Ленина 5".into(), personal: false, ..Default::default() };
    let full = Settings {
        personal: true,
        proven: true,
        mail: Some(mail::Account { address: "kopi@mail.ru".into(), password: String::new(), since: 0 }),
        community: Some(community::Account { owner: 1, ..account.clone() }),
        owner_page: "vk.com/ivanov".into(),
        ..new.clone()
    };
    let typed: [String; 6] =
        ["Ленина 5", "kopi@mail.ru", "0123456789abcdef", "vk.com/kopicentr", "0123456789abcdef0123456789abcdef", "vk.com/ivanov"].map(Into::into);
    let blank: [String; 6] = Default::default();
    let owner = Settings { community: Some(account), ..new.clone() };
    let personal = Settings { personal: true, ..new.clone() };
    let quiet = [None, None, None];
    let trouble = [Some("Chrome закрыт, личку VK не вижу".into()), None, None];
    let good = "Почта подключена, теперь слежу и за ней! Нажмите «Дальше».";
    let bad = "Mail.ru не пустил. Проверьте адрес. Пароль нужен тот, что создан для кота, с «Полным доступом к Почте», а не обычный.";
    let shots = [
        ("start", Page::Start, &new, &quiet, &typed, None, Pose::Awake),
        ("personal", Page::Personal, &personal, &quiet, &typed, None, Pose::Awake),
        ("mail", Page::Mail, &new, &quiet, &typed, None, Pose::Awake),
        ("mail-empty", Page::Mail, &new, &quiet, &blank, Some(bad), Pose::Blind),
        ("mail-done", Page::Mail, &full, &quiet, &typed, Some(good), Pose::Happy),
        ("community", Page::Community, &new, &quiet, &typed, None, Pose::Awake),
        ("owner", Page::Owner, &owner, &quiet, &typed, None, Pose::Awake),
        ("done", Page::Done, &full, &quiet, &typed, None, Pose::Happy),
        ("trouble", Page::Done, &full, &trouble, &typed, None, Pose::Awake),
    ];
    let mut all = Vec::new();
    for (name, page, s, notes, typed, speech, pose) in shots {
        let canvas = Canvas::new(pages::WIDTH, pages::HEIGHT, scale)?;
        let fonts = Fonts::new(&canvas)?;
        let mut stage = Stage::default();
        (0..80).for_each(|_| stage.advance(0.031, &[], None, pose));
        let view = View { s, notes, browsers: &[0, 1, 2], autostart: true, typed, speech: speech.unwrap_or(page.hint(s)), busy: false };
        let items = pages::build(page, &view, &canvas, &fonts);
        canvas.draw(None, || pages::paint(&canvas, &fonts, &items, &view, &stage, None))?;
        all.push((name, canvas));
    }
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(field: Field) -> HWND {
        with(|w| w.controls.iter().find(|(i, _)| matches!(&w.items[*i], Item::Edit(_, f, _) if *f == field)).unwrap().1).unwrap()
    }

    fn type_in(field: Field, text: &str) {
        unsafe { SetWindowTextW(control(field), &HSTRING::from(text)) }.unwrap();
    }

    fn speech() -> String {
        with(|w| w.speech.clone()).unwrap()
    }

    #[test]
    fn fits_low_screens() {
        // 1366 x 768 at 125%, less the taskbar and the title bar.
        let canvas = Canvas::new(pages::WIDTH, pages::HEIGHT, fitting_scale(1.25, 1360, 670)).unwrap();
        assert!((660..=670).contains(&canvas.size.1), "{:?}", canvas.size);
        assert_eq!(fitting_scale(1.25, 1900, 980), 1.25);
        assert_eq!(fitting_scale(1.0, 1360, 690), 1.0);
    }

    #[test]
    fn walks_through_the_pages_and_keeps_what_is_typed() {
        open(HWND::default(), Settings { personal: false, ..Default::default() }, Default::default()).unwrap();
        assert_eq!(with(|w| w.page), Some(Page::Start));
        type_in(Field::Point, " Ленина 5 ");
        command(WPARAM(ENTER));
        assert_eq!(with(|w| (w.page, w.s.point.clone())), Some((Page::Personal, "Ленина 5".into())), "Enter presses the main button");

        act(Act::Go(Page::Mail));
        act(Act::ConnectMail);
        assert!(speech().contains("адрес"), "{}", speech());
        type_in(Field::Mail, "kopi@mail.ru");
        act(Act::ConnectMail);
        assert!(speech().contains("пароля"), "{}", speech());
        act(Act::Go(Page::Community));
        act(Act::ConnectCommunity);
        assert!(speech().contains("ключа"), "{}", speech());
        act(Act::Go(Page::Mail));
        assert_eq!(with(|w| w.field(Field::Mail)).unwrap(), "kopi@mail.ru");

        let account = mail::Account { address: "kopi@mail.ru".into(), password: "p".into(), since: 1 };
        finish(Outcome::good("ok", Some(Box::new(|s| s.mail = Some(account)))));
        assert!(
            with(|w| w.items.iter().any(|i| matches!(i, Item::Button(_, _, Act::DisconnectMail, _)))).unwrap(),
            "the page shows that mail is connected"
        );
        assert!(!with(|w| w.busy).unwrap());
        command(WPARAM(ESCAPE));
        assert!(window().is_none());
    }

    #[test]
    fn only_a_fresh_message_passes_the_test() {
        open(HWND::default(), Settings::default(), Default::default()).unwrap();
        let start = Instant::now() + Duration::from_secs(60);
        with(|w| w.testing = Some(start));
        caught(start - Duration::from_secs(30));
        assert!(with(|w| w.testing.is_some()).unwrap(), "an old notification proves nothing");
        caught(start + Duration::from_secs(1));
        assert!(speech().contains("Поймал"));
        close();
    }

    /// Opens the window from inside a window procedure, as the cat's menu does.
    extern "system" fn opener(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_APP {
            open(HWND::default(), Settings::default(), Default::default()).unwrap();
        }
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }

    #[test]
    fn opens_again_from_the_menu() {
        unsafe {
            let class = w!("KuramychOpener");
            RegisterClassExW(&WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(opener),
                lpszClassName: class,
                ..Default::default()
            });
            let none = (HWND::default(), HMENU::default(), HINSTANCE::default());
            let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), class, w!(""), WS_POPUP, 0, 0, 1, 1, none.0, none.1, none.2, None).unwrap();
            // The first time at the start of the program, then from the menu.
            open(HWND::default(), Settings::default(), Default::default()).unwrap();
            close();
            for _ in 0..3 {
                PostMessageW(hwnd, WM_APP, WPARAM(0), LPARAM(0)).unwrap();
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                assert!(window().is_some());
                close();
            }
        }
    }

    #[test]
    fn links_become_names() {
        for (link, name) in [
            ("https://vk.com/kopicentr", "kopicentr"),
            ("vk.ru/club123/", "club123"),
            ("@ivanov", "ivanov"),
            ("https://vk.com/a.b_c?w=wall-1", "a.b_c"),
            ("vk.com/x\" & calc", "xcalc"),
            ("", ""),
        ] {
            assert_eq!(page_name(link), name);
        }
    }

    #[test]
    fn passwords_are_never_drawn() {
        let shown = |s: &str| -> usize {
            let c = Canvas::new(pages::WIDTH, pages::HEIGHT, 1.0).unwrap();
            let fonts = Fonts::new(&c).unwrap();
            let mut typed: [String; 6] = Default::default();
            typed[Field::MailPassword as usize] = s.into();
            let view = View {
                s: &Settings::default(),
                notes: &[None, None, None],
                browsers: &[0],
                autostart: false,
                typed: &typed,
                speech: "",
                busy: false,
            };
            let items = pages::build(Page::Mail, &view, &c, &fonts);
            c.draw(None, || pages::paint(&c, &fonts, &items, &view, &Stage::default(), None)).unwrap();
            c.pixels().iter().map(|b| *b as usize).sum()
        };
        assert_eq!(shown("secret"), shown("iiiiii"));
        assert_ne!(shown("secret"), shown("secrets"));
    }
}
