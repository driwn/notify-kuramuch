//! The cat's own window with VK and MAX, in the engine that comes with Windows (WebView2). It stays
//! hidden, and the cat reads what the pages receive from their servers; nothing is sent or clicked
//! for the employee. Everything here runs on the main thread. The window is never borrowed while the
//! engine is called: it may call back at once.
use crate::{
    chats::{Chats, Sign, REMINDER},
    inbox::{Key, Source},
    report,
    settings::{self, log},
    text::{from_base64, unix_now},
    wire,
    worker::Event,
};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::HashSet,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    core::{s, w, Interface, Result, HRESULT, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::{GetSysColorBrush, COLOR_WINDOW},
        System::{Com::*, LibraryLoader::*, WinRT::EventRegistrationToken},
        UI::{HiDpi::*, Shell::ShellExecuteW, WindowsAndMessaging::*},
    },
};

const COUNT: usize = 2;
const SOURCES: [Source; COUNT] = [Source::Personal, Source::Max];
/// Only chats, the lightest version of VK: about 55 MB, while the ordinary one takes 200 and more.
const HOMES: [&str; COUNT] = ["https://web.vk.me", "https://web.max.ru"];
const FILES: [&str; COUNT] = ["vk-chats.txt", "max-chats.txt"];
/// The installer of the engine, from the documentation of Microsoft.
const ENGINE: &str = "https://go.microsoft.com/fwlink/p/?LinkId=2124703";
/// Smaller pages lose their buttons: the sign-in page of MAX does not scroll.
const ROOM: (f64, f64) = (1000.0, 760.0);
/// Hidden pages must keep their timers: MAX is asked every 30 seconds whether it is there.
const ARGUMENTS: &str = "--disable-features=IntensiveWakeUpThrottling";
/// Both servers answer at least twice a minute.
const QUIET: Duration = Duration::from_secs(120);
/// A page that shows no messages after this time asks to sign in.
const START: Duration = Duration::from_secs(40);
const RELOAD: Duration = Duration::from_secs(180);
/// In the morning the cat may start before the internet does.
const RELOAD_OFFLINE: Duration = Duration::from_secs(30);
const RELOAD_LOGIN: Duration = Duration::from_secs(600);
const RETRY_ENGINE: Duration = Duration::from_secs(30);
/// Nobody waits longer for a window of the engine.
const STUCK: Duration = Duration::from_secs(60);

type Emit = Rc<dyn Fn(Event)>;

struct Site {
    /// Set while this source is on.
    emit: Option<Emit>,
    chats: Chats,
    saved: String,
    controller: Option<ICoreWebView2Controller>,
    view: Option<ICoreWebView2>,
    /// The engine has been asked for a window, and when.
    asked: Option<Instant>,
    /// Requests whose answers will be read, by session and number.
    requests: HashSet<String>,
    /// When the page was last opened anew, and whether it could not be loaded.
    opened: Instant,
    broken: bool,
    signed: bool,
    /// The last sign of life while signed in.
    alive: Option<Instant>,
    note: Option<String>,
    /// The chat to open as soon as there is a page.
    wanted: Option<String>,
}

impl Site {
    fn new() -> Self {
        Self {
            emit: None,
            chats: Chats::default(),
            saved: String::new(),
            controller: None,
            view: None,
            asked: None,
            requests: HashSet::new(),
            opened: Instant::now(),
            broken: false,
            signed: false,
            alive: None,
            note: None,
            wanted: None,
        }
    }
}

struct Web {
    hwnd: HWND,
    environment: Option<ICoreWebView2Environment>,
    /// When the engine was last started.
    started: Option<Instant>,
    /// Windows has no engine.
    missing: bool,
    version: String,
    browser: u32,
    sites: [Site; COUNT],
    /// The page to show, and whether the window is on the screen.
    shown: usize,
    visible: bool,
    /// Memory of the engine last written to the log, and when it was measured.
    memory: (f64, Instant),
}

thread_local!(static WEB: RefCell<Option<Web>> = const { RefCell::new(None) });

fn with<R>(f: impl FnOnce(&mut Web) -> R) -> Option<R> {
    WEB.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.as_mut().map(f)))
}

fn index(source: Source) -> Option<usize> {
    SOURCES.iter().position(|s| *s == source)
}

fn label(site: usize) -> &'static str {
    SOURCES[site].label()
}

/// How a page is doing.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Health {
    Fine,
    /// Just opened, nothing is known yet.
    Opening,
    /// Messages used to come and stopped.
    Lost,
    /// The page could not be loaded.
    Offline,
    SignedOut,
    /// Windows has no engine.
    NoEngine,
    /// The engine gives no window.
    Stuck,
}

/// `opened` is how long ago the page was opened, `alive` how long ago it last gave a sign of life.
fn health(signed: bool, broken: bool, opened: Duration, alive: Option<Duration>) -> Health {
    match (signed, broken, alive) {
        (true, _, Some(quiet)) if quiet < QUIET => Health::Fine,
        (_, true, _) => Health::Offline,
        (true, ..) => Health::Lost,
        // MAX connects again from time to time and greets the account a moment later.
        (false, _, Some(quiet)) if quiet < QUIET => Health::Opening,
        _ if opened < START => Health::Opening,
        _ => Health::SignedOut,
    }
}

/// What to tell the employee, in one line of the yellow card. None changes nothing.
pub fn words(h: Health, name: &str) -> Option<Option<String>> {
    match h {
        Health::Fine => Some(None),
        Health::Opening => None,
        Health::Lost => Some(Some(format!("сообщения {name} не приходят, пробую снова"))),
        Health::Offline => Some(Some(format!("нет связи с {name}, проверьте интернет"))),
        Health::SignedOut => Some(Some(format!("нужно войти в {name}. Нажмите сюда"))),
        Health::NoEngine => Some(Some("нужна программа Microsoft. Нажмите сюда".into())),
        Health::Stuck => Some(Some(format!("не могу открыть окно {name}, пробую снова"))),
    }
}

/// Whether to open the page anew. A page somebody is looking at is left alone for longer.
fn renew(h: Health, opened: Duration, looked_at: bool) -> bool {
    match h {
        Health::Offline => opened >= RELOAD_OFFLINE,
        Health::Lost => opened >= if looked_at { RELOAD_LOGIN } else { RELOAD },
        Health::SignedOut => !looked_at && opened >= RELOAD_LOGIN,
        _ => false,
    }
}

/// Answers of VK that may have messages or names in them; the rest is not even read.
fn worth_reading(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let last = path.rsplit('/').next().unwrap_or("");
    let poll = ["ruim", "nim", "im"].iter().any(|p| last.strip_prefix(p).is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit())));
    poll || last.starts_with("messages.") || ["execute", "batch.call", "users.get"].contains(&last)
}

/// The address of a page for the report: numbers of people are hidden.
fn place(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let path = rest.split(['?', '#']).next().unwrap_or("");
    let hide = |p: &str| if p.bytes().filter(u8::is_ascii_digit).count() > 2 || p.len() > 40 { "*".to_owned() } else { p.to_owned() };
    path.split('/').map(hide).collect::<Vec<_>>().join("/")
}

/// The page of one chat. That of MAX is known from its own code, that of VK from its other versions.
fn chat_page(site: usize, id: u64) -> String {
    match id as i64 {
        REMINDER => HOMES[site].into(),
        id if site == 0 => format!("{}/convo/{id}", HOMES[0]),
        id => format!("{}/{id}", HOMES[1]),
    }
}

/// A string given by the engine, which has to be freed.
fn taken(get: impl FnOnce(*mut PWSTR) -> Result<()>) -> String {
    let mut p = PWSTR::null();
    if get(&mut p).is_err() || p.is_null() {
        return String::new();
    }
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0.cast()));
        s
    }
}

/// Turns a source on, or off without `emit`. Waiting chats are kept on the disk while it is on.
pub fn set(source: Source, emit: Option<impl Fn(Event) + 'static>) {
    let Some(site) = index(source) else { return };
    let on = emit.is_some();
    if on {
        ensure();
    }
    let old = with(|w| {
        let old = std::mem::replace(&mut w.sites[site], Site::new());
        let s = &mut w.sites[site];
        s.emit = emit.map(|e| Rc::new(e) as Emit);
        if on {
            s.saved = settings::load_secret(FILES[site]).unwrap_or_default();
            s.chats = Chats::parse(&s.saved);
        }
        old.controller
    });
    if let Some(Some(c)) = old {
        let _ = unsafe { c.Close() };
    }
    if on {
        publish(site);
        open_pages();
    } else {
        settings::remove(FILES[site]);
        if with(|w| w.shown == site && w.visible) == Some(true) {
            hide();
        }
    }
}

/// Sends the cards to the cat and keeps them for the next start.
fn publish(site: usize) {
    let Some(Some((emit, cards, text))) = with(|w| {
        let s = &mut w.sites[site];
        s.chats.changed = false;
        let text = s.chats.print(unix_now());
        let text = (text != s.saved).then(|| {
            s.saved = text.clone();
            text
        });
        Some((s.emit.clone()?, s.chats.cards(SOURCES[site]), text))
    }) else {
        return;
    };
    if let Some(text) = text {
        settings::save_secret(FILES[site], &text);
    }
    emit(Event::Snapshot(cards));
}

/// An employee has closed a card.
pub fn dismiss(key: Key) {
    let Some(site) = index(key.source) else { return };
    with(|w| w.sites[site].chats.close(key.id as i64));
    publish(site);
}

/// Data of a page: messages, names, signs of life.
fn arrived(site: usize, v: &Value) {
    let now = unix_now();
    let Some((changed, joined)) = with(|w| {
        let s = &mut w.sites[site];
        let sign = if site == 0 { s.chats.vk(v, now) } else { s.chats.max(v, now) };
        let before = s.signed;
        match sign {
            Sign::SignedIn => s.signed = true,
            Sign::SignedOut => (s.signed, s.alive) = (false, None),
            _ => {}
        }
        if s.signed && sign != Sign::Nothing {
            s.alive = Some(Instant::now());
        }
        (s.chats.changed, s.signed && !before)
    }) else {
        return;
    };
    if changed {
        publish(site);
    }
    if joined {
        log(&format!("{}: messages come", label(site)));
        tell(site, None);
        if let Some(emit) = with(|w| w.sites[site].emit.clone()).flatten() {
            emit(Event::SignedIn);
        }
    }
}

fn tell(site: usize, note: Option<String>) {
    let emit = with(|w| {
        let s = &mut w.sites[site];
        s.note = note.clone();
        s.emit.clone()
    });
    if let Some(emit) = emit.flatten() {
        emit(Event::Problem(note));
    }
}

/// Runs once a second.
fn watch() {
    let now = Instant::now();
    let Some((ready, retry, visible)) = with(|w| {
        let on = w.sites.iter().any(|s| s.emit.is_some());
        let late = w.started.is_none_or(|t| now - t >= RETRY_ENGINE);
        (w.environment.is_some(), on && w.environment.is_none() && late, w.visible.then_some(w.shown))
    }) else {
        return;
    };
    if retry {
        start();
    }
    for (site, name) in HOMES.iter().enumerate() {
        let state = with(|w| {
            let missing = w.missing;
            let s = &mut w.sites[site];
            s.emit.as_ref()?;
            let opened = now.saturating_duration_since(s.opened);
            let alive = s.alive.map(|t| now.saturating_duration_since(t));
            let stuck = ready && s.view.is_none() && s.asked.is_some_and(|t| now - t > STUCK);
            if stuck {
                s.asked = None;
            }
            Some((health(s.signed, s.broken, opened, alive), opened, s.view.clone(), s.note.clone(), missing, stuck))
        });
        let Some(Some((h, opened, view, before, missing, stuck))) = state else { continue };
        let note = if missing {
            words(Health::NoEngine, label(site))
        } else if view.is_none() {
            words(if stuck || opened > STUCK { Health::Stuck } else { Health::Opening }, label(site))
        } else {
            words(h, label(site))
        };
        if let Some(note) = note.filter(|n| *n != before) {
            tell(site, note);
        }
        if let Some(v) = view.filter(|_| renew(h, opened, visible == Some(site))) {
            log(&format!("{}: {h:?}, opening again", label(site)));
            go(site, &v, name);
        }
    }
    if ready {
        // An engine that gives no windows at all is started anew.
        with(|w| {
            let idle = w.sites.iter().all(|s| s.view.is_none());
            if idle && w.sites.iter().any(|s| s.emit.is_some() && s.asked.is_none()) {
                w.environment = None;
            }
        });
        open_pages();
    }
    measure(now);
}

/// The engine is by far the largest part of the program, so its growth is written down.
fn measure(now: Instant) {
    let Some(Some(root)) = with(|w| {
        let due = w.browser != 0 && now - w.memory.1 >= Duration::from_secs(60);
        due.then(|| {
            w.memory.1 = now;
            w.browser
        })
    }) else {
        return;
    };
    let (count, mb) = report::family(root);
    with(|w| {
        if mb >= w.memory.0 + 100.0 {
            w.memory.0 = mb;
            log(&format!("engine {mb:.0} MB in {count} processes, window {}", if w.visible { "open" } else { "hidden" }));
        }
    });
}

fn go(site: usize, view: &ICoreWebView2, url: &str) {
    with(|w| {
        let s = &mut w.sites[site];
        (s.opened, s.broken, s.signed, s.alive) = (Instant::now(), false, false, None);
        s.requests.clear();
    });
    if let Err(e) = unsafe { view.Navigate(&HSTRING::from(url)) } {
        log(&format!("{}: page not opened: {e}", label(site)));
        // The engine is gone.
        reset();
    }
}

fn reset() {
    let old = with(|w| {
        w.environment = None;
        w.browser = 0;
        w.memory.0 = 0.0;
        w.sites
            .iter_mut()
            .filter_map(|s| {
                (s.view, s.asked, s.signed, s.alive, s.opened) = (None, None, false, None, Instant::now());
                s.controller.take()
            })
            .collect::<Vec<_>>()
    });
    for c in old.into_iter().flatten() {
        let _ = unsafe { c.Close() };
    }
}

/// Shows a page, or one chat of it. False when Windows has no engine: its installer is then opened
/// in the browser.
pub fn show(source: Source, chat: Option<u64>) -> bool {
    let Some(site) = index(source) else { return true };
    if loader().is_ok_and(|l| l.version().is_none()) {
        unsafe { ShellExecuteW(HWND::default(), w!("open"), &HSTRING::from(ENGINE), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
        return false;
    }
    ensure();
    let page = chat.map(|id| chat_page(site, id));
    let Some((hwnd, view)) = with(|w| {
        (w.shown, w.visible) = (site, true);
        let s = &mut w.sites[site];
        // Without a page yet, or before signing in, the chat waits.
        if s.view.is_none() || !s.signed {
            s.wanted = page.clone();
        }
        (w.hwnd, s.view.clone().filter(|_| s.signed))
    }) else {
        return true;
    };
    unsafe {
        let title = if site == 0 { "Личка VK" } else { "MAX" };
        let _ = SetWindowTextW(hwnd, &HSTRING::from(format!("{title}: окно Мистера Курамыча")));
        let _ = ShowWindow(hwnd, if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
        let _ = SetForegroundWindow(hwnd);
    }
    arrange();
    if let (Some(v), Some(page)) = (view, page) {
        let now = taken(|p| unsafe { v.Source(p) });
        if now.split(['?', '#']).next().unwrap_or("").trim_end_matches('/') != page {
            go(site, &v, &page);
        }
    }
    true
}

pub fn hide() {
    let Some((hwnd, view, shown)) = with(|w| {
        w.visible = false;
        (w.hwnd, w.sites[w.shown].view.clone(), w.shown)
    }) else {
        return;
    };
    let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
    arrange();
    // Links may have led away from the messages.
    if let Some(v) = view {
        let now = taken(|p| unsafe { v.Source(p) });
        log(&format!("{}: hidden at {}", label(shown), place(&now)));
        if with(|w| w.sites[shown].signed) == Some(true) && !now.starts_with(HOMES[shown]) {
            go(shown, &v, HOMES[shown]);
        }
    }
}

/// Lets the engine write everything down before the program ends.
pub fn close() {
    reset();
}

/// For the error report.
pub fn about() -> Option<String> {
    let (version, root, views) = with(|w| {
        let views: Vec<_> = w.sites.iter().map(|s| (s.view.clone(), s.signed, s.alive.map(|t| t.elapsed().as_secs()))).collect();
        (w.version.clone(), w.browser, views)
    })?;
    let (count, mb) = report::family(root);
    let mut out = format!("Окно: движок {}, {mb:.0} МБ в {count} процессах\n", if version.is_empty() { "не запущен" } else { &version });
    for (i, (view, signed, alive)) in views.into_iter().enumerate() {
        let Some(v) = view else { continue };
        let life = alive.map_or("сигналов нет".into(), |s| format!("сигнал {s} с назад"));
        let state = if signed { "вход есть" } else { "входа нет" };
        out += &format!("{}: {}, {state}, {life}\n", label(i), place(&taken(|p| unsafe { v.Source(p) })));
    }
    Some(out)
}

/// Creates the hidden window.
fn ensure() {
    if WEB.with(|w| w.borrow().is_some()) {
        return;
    }
    let hwnd = match window() {
        Ok(h) => h,
        Err(e) => return log(&format!("window for pages: {e}")),
    };
    let web = Web {
        hwnd,
        environment: None,
        started: None,
        missing: false,
        version: String::new(),
        browser: 0,
        sites: std::array::from_fn(|_| Site::new()),
        shown: 0,
        visible: false,
        memory: (0.0, Instant::now()),
    };
    WEB.with(|w| *w.borrow_mut() = Some(web));
    unsafe { SetTimer(hwnd, 1, 1000, None) };
}

fn window() -> Result<HWND> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let class = w!("KuramychWeb");
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: class,
            hIcon: crate::app_icon(),
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW)?,
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            ..Default::default()
        });
        let scale = GetDpiForSystem() as i32;
        let mut area = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut area).cast()), Default::default())?;
        let (w, h) = ((1040 * scale / 96).min(area.right - area.left), (820 * scale / 96).min(area.bottom - area.top));
        let (x, y) = (area.left + (area.right - area.left - w) / 2, area.top + (area.bottom - area.top - h) / 2);
        let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
        let none = (HWND::default(), HMENU::default(), HINSTANCE::default());
        CreateWindowExW(WINDOW_EX_STYLE(0), class, w!("Мистер Курамыч"), style, x, y, w, h, none.0, none.1, none.2, None)
    }
}

extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => watch(),
        WM_SIZE => arrange(),
        WM_SETFOCUS => {
            if let Some(Some(c)) = with(|w| w.sites[w.shown].controller.clone()) {
                let _ = unsafe { c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
            }
        }
        WM_CLOSE => hide(),
        WM_DPICHANGED => unsafe {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER);
        },
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

/// Sizes, visibility, sound and memory of the pages. A hidden page makes no sound: the cat has his own.
fn arrange() {
    let Some((hwnd, controllers, shown, visible)) = with(|w| {
        let c: Vec<_> = w.sites.iter().map(|s| s.controller.clone()).collect();
        (w.hwnd, c, w.shown, w.visible)
    }) else {
        return;
    };
    unsafe {
        let mut area = RECT::default();
        let _ = GetClientRect(hwnd, &mut area);
        let small = IsIconic(hwnd).as_bool();
        let units = |v: i32| v as f64 * 96.0 / GetDpiForWindow(hwnd).max(1) as f64;
        let fit = (units(area.right) / ROOM.0).min(units(area.bottom) / ROOM.1);
        for (i, c) in controllers.into_iter().enumerate() {
            let Some(c) = c else { continue };
            let on = i == shown && visible && !small;
            if !small {
                let _ = c.SetBounds(area);
                let _ = c.SetZoomFactor(fit.clamp(0.4, 1.0));
            }
            let _ = c.SetIsVisible(on);
            let Ok(view) = c.CoreWebView2() else { continue };
            if let Ok(v) = view.cast::<ICoreWebView2_8>() {
                let _ = v.SetIsMuted(!on);
            }
            if let Ok(v) = view.cast::<ICoreWebView2_19>() {
                let level = if on { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW };
                let _ = v.SetMemoryUsageTargetLevel(level);
            }
        }
    }
}

type Create = unsafe extern "system" fn(PCWSTR, PCWSTR, *mut core::ffi::c_void, *mut core::ffi::c_void) -> HRESULT;
type Version = unsafe extern "system" fn(PCWSTR, *mut PWSTR) -> HRESULT;

/// A small file of Microsoft that finds the engine. It is kept inside this exe and lies next to the
/// data of the pages.
struct Loader(HMODULE);

fn folder() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Kotik");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn loader() -> std::result::Result<Loader, String> {
    let file = folder().ok_or("no folder for the engine")?.join("WebView2Loader.dll");
    let bytes = include_bytes!("../assets/WebView2Loader.dll");
    if std::fs::read(&file).ok().as_deref() != Some(bytes) {
        std::fs::write(&file, bytes).map_err(|e| e.to_string())?;
    }
    unsafe { LoadLibraryW(&HSTRING::from(file.as_os_str())) }.map(Loader).map_err(|e| e.to_string())
}

impl Loader {
    /// The version of the engine, None when Windows has none.
    fn version(&self) -> Option<String> {
        let find: Version = unsafe { std::mem::transmute(GetProcAddress(self.0, s!("GetAvailableCoreWebView2BrowserVersionString"))?) };
        Some(taken(|p| unsafe { find(PCWSTR::null(), p) }.ok())).filter(|v| !v.is_empty())
    }

    fn create(&self, done: &ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler) -> std::result::Result<(), String> {
        let create = unsafe { GetProcAddress(self.0, s!("CreateCoreWebView2EnvironmentWithOptions")) }.ok_or("no function in the loader")?;
        let create: Create = unsafe { std::mem::transmute(create) };
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe { options.set_additional_browser_arguments(ARGUMENTS.into()) };
        let options = ICoreWebView2EnvironmentOptions::from(options);
        let data = HSTRING::from(folder().ok_or("no folder for the engine")?.join("web").as_os_str());
        unsafe { create(PCWSTR::null(), PCWSTR(data.as_ptr()), options.as_raw(), done.as_raw()) }.ok().map_err(|e| e.to_string())
    }
}

/// Starts the engine; the pages open when it answers.
fn start() {
    with(|w| w.started = Some(Instant::now()));
    let done = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(|result, env| {
        let Some(env) = env.filter(|_| result.is_ok()) else {
            log(&format!("engine not started: {result:?}"));
            return Ok(());
        };
        let version = taken(|p| unsafe { env.BrowserVersionString(p) });
        log(&format!("engine {version}"));
        with(|w| (w.version, w.environment) = (version, Some(env)));
        open_pages();
        Ok(())
    }));
    let started = loader().and_then(|l| {
        let missing = l.version().is_none();
        with(|w| w.missing = missing);
        if missing {
            return Err("Windows has no WebView2".into());
        }
        l.create(&done)
    });
    if let Err(e) = started {
        log(&format!("engine not started: {e}"));
    }
}

/// Asks the engine for the pages that are on and not there yet.
fn open_pages() {
    for site in 0..COUNT {
        let Some(Some((env, hwnd))) = with(|w| {
            let env = w.environment.clone()?;
            let s = &mut w.sites[site];
            if s.emit.is_none() || s.view.is_some() || s.asked.is_some() {
                return None;
            }
            (s.asked, s.opened) = (Some(Instant::now()), Instant::now());
            Some((env, w.hwnd))
        }) else {
            continue;
        };
        let made = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
            match controller.filter(|_| result.is_ok()) {
                Some(c) => {
                    if let Err(e) = ready(site, c) {
                        log(&format!("{}: page not connected: {e}", label(site)));
                    }
                }
                None => log(&format!("{}: no window: {result:?}", label(site))),
            }
            Ok(())
        }));
        if let Err(e) = unsafe { env.CreateCoreWebView2Controller(hwnd, &made) } {
            log(&format!("{}: no window: {e}", label(site)));
        }
    }
}

fn ready(site: usize, controller: ICoreWebView2Controller) -> Result<()> {
    // Turned off in the meantime, or a second window for the same page.
    if with(|w| w.sites[site].emit.is_none() || w.sites[site].view.is_some()) != Some(false) {
        return unsafe { controller.Close() };
    }
    unsafe {
        let view = controller.CoreWebView2()?;
        let mut token = EventRegistrationToken::default();
        // No notifications from here: showing messages is the cat's work.
        let deny = PermissionRequestedEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
            args.PermissionKind(&mut kind)?;
            if kind == COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS {
                args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
            }
            Ok(())
        }));
        view.add_PermissionRequested(&deny, &mut token)?;
        let loaded = NavigationCompletedEventHandler::create(Box::new(move |view, args| {
            let Some(args) = args else { return Ok(()) };
            let (mut good, mut why) = (BOOL::default(), COREWEBVIEW2_WEB_ERROR_STATUS::default());
            args.IsSuccess(&mut good)?;
            args.WebErrorStatus(&mut why)?;
            // A page that was left for another one has not failed.
            let bad = !good.as_bool() && why != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED;
            let at = view.map(|v| place(&taken(|p| v.Source(p)))).unwrap_or_default();
            log(&format!("{}: page {at} {}", label(site), if bad { format!("failed, reason {}", why.0) } else { "opened".into() }));
            with(|w| w.sites[site].broken = bad);
            Ok(())
        }));
        view.add_NavigationCompleted(&loaded, &mut token)?;
        let failed = ProcessFailedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            args.ProcessFailedKind(&mut kind)?;
            log(&format!("{}: process of the engine failed, kind {}", label(site), kind.0));
            match kind {
                COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => reset(),
                COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => {
                    if let Some(Some(v)) = with(|w| w.sites[site].view.clone()) {
                        go(site, &v, HOMES[site]);
                    }
                }
                _ => {}
            }
            Ok(())
        }));
        view.add_ProcessFailed(&failed, &mut token)?;
        listen(site, &view)?;
        with(|w| {
            let _ = view.BrowserProcessId(&mut w.browser);
            let s = &mut w.sites[site];
            (s.view, s.controller) = (Some(view.clone()), Some(controller));
        });
        arrange();
        go(site, &view, HOMES[site]);
    }
    Ok(())
}

/// The first page after signing in: the chat that was clicked before.
fn follow(site: usize) {
    let Some((Some(view), Some(page))) = with(|w| {
        let s = &mut w.sites[site];
        if s.signed {
            (s.view.clone(), s.wanted.take())
        } else {
            (None, None)
        }
    }) else {
        return;
    };
    go(site, &view, &page);
}

fn call(view: &ICoreWebView2, session: &str, method: &str, params: Value, then: impl FnOnce(Value) + 'static) {
    let (method, params) = (HSTRING::from(method), HSTRING::from(params.to_string()));
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, json| {
        if result.is_ok() {
            then(serde_json::from_str(&json).unwrap_or_default());
        }
        Ok(())
    }));
    unsafe {
        let _ = match (session.is_empty(), view.cast::<ICoreWebView2_11>()) {
            (false, Ok(v)) => v.CallDevToolsProtocolMethodForSession(&HSTRING::from(session), &method, &params, &handler),
            _ => view.CallDevToolsProtocolMethod(&method, &params, &handler),
        };
    }
}

/// Subscribes to what the page receives: answers of the servers in VK, frames of a socket in MAX.
fn listen(site: usize, view: &ICoreWebView2) -> Result<()> {
    let names: &[&str] = if site == 0 {
        &["Network.responseReceived", "Network.loadingFinished", "Network.loadingFailed", "Target.attachedToTarget"]
    } else {
        &["Network.webSocketCreated", "Network.webSocketFrameReceived", "Target.attachedToTarget"]
    };
    for name in names.iter().copied() {
        let me = view.clone();
        let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let json = taken(|p| unsafe { args.ParameterObjectAsJson(p) });
            let session = args.cast::<ICoreWebView2DevToolsProtocolEventReceivedEventArgs2>().map(|a| taken(|p| unsafe { a.SessionId(p) }));
            event(site, &me, name, &session.unwrap_or_default(), &serde_json::from_str(&json).unwrap_or_default());
            follow(site);
            Ok(())
        }));
        let mut token = EventRegistrationToken::default();
        unsafe { view.GetDevToolsProtocolEventReceiver(&HSTRING::from(name))?.add_DevToolsProtocolEventReceived(&handler, &mut token)? };
    }
    call(view, "", "Network.enable", json!({ "maxTotalBufferSize": 10_000_000, "maxResourceBufferSize": 5_000_000 }), |_| {});
    call(view, "", "Target.setAutoAttach", json!({ "autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true }), |_| {});
    Ok(())
}

fn event(site: usize, view: &ICoreWebView2, name: &str, session: &str, e: &Value) {
    let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
    let key = format!("{session}/{}", text(&e["requestId"]));
    match name {
        "Network.responseReceived" if worth_reading(e["response"]["url"].as_str().unwrap_or("")) => {
            with(|w| w.sites[site].requests.insert(key));
        }
        "Network.loadingFailed" => {
            with(|w| w.sites[site].requests.remove(&key));
        }
        "Network.loadingFinished" if with(|w| w.sites[site].requests.remove(&key)) == Some(true) => {
            call(view, session, "Network.getResponseBody", json!({ "requestId": e["requestId"] }), move |answer| {
                let body = answer["body"].as_str().unwrap_or("");
                let read = if answer["base64Encoded"] == true { serde_json::from_slice(&from_base64(body)) } else { serde_json::from_str(body) };
                if let Ok(v) = read {
                    arrived(site, &v);
                }
            });
        }
        // After a new connection the account has to be confirmed again.
        "Network.webSocketCreated" => {
            with(|w| w.sites[site].signed = false);
        }
        "Network.webSocketFrameReceived" if e["response"]["opcode"] == 2 => {
            if let Some(v) = wire::frame(&from_base64(e["response"]["payloadData"].as_str().unwrap_or(""))) {
                arrived(site, &v);
            }
        }
        "Target.attachedToTarget" => call(view, &text(&e["sessionId"]), "Network.enable", json!({}), |_| {}),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn s(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn a_silent_page_is_noticed() {
        assert_eq!(health(false, false, s(5), None), Health::Opening);
        assert_eq!(health(false, false, s(50), None), Health::SignedOut);
        assert_eq!(health(false, true, s(5), None), Health::Offline);
        assert_eq!(health(true, false, s(5000), Some(s(30))), Health::Fine);
        assert_eq!(health(true, false, s(5000), Some(s(130))), Health::Lost);
        assert_eq!(health(true, true, s(5000), Some(s(1))), Health::Fine, "messages come, whatever happened to a page");
        assert_eq!(health(false, false, s(5000), Some(s(40))), Health::Opening, "MAX is connecting again");
        assert!(words(Health::Opening, "VK").is_none(), "an opening page changes nothing on the cat");
        for h in [Health::Lost, Health::Offline, Health::SignedOut] {
            assert!(words(h, "MAX").unwrap().unwrap().contains("MAX"));
        }
    }

    #[test]
    fn a_page_in_use_is_not_pulled_away() {
        assert!(renew(Health::Lost, s(180), false) && !renew(Health::Lost, s(180), true));
        assert!(renew(Health::Offline, s(30), true));
        assert!(renew(Health::SignedOut, s(600), false) && !renew(Health::SignedOut, s(6000), true));
        assert!(!renew(Health::Fine, s(6000), false) && !renew(Health::Lost, s(100), false));
    }

    #[test]
    fn only_useful_answers_are_read() {
        for good in [
            "https://api.vk.me/ruim123456?act=a_check&key=1",
            "https://im.vk.com/nim123456",
            "https://api.vk.me/method/execute?v=5.2",
            "https://api.vk.me/method/messages.getConversationsById",
            "https://api.vk.me/method/users.get",
        ] {
            assert!(worth_reading(good), "{good}");
        }
        for bad in ["https://api.vk.me/method/store.getStickersKeywords", "https://api.vk.me/qim1755", "https://vk.ru/images/im", "https://a.ru/a.js"]
        {
            assert!(!worth_reading(bad), "{bad}");
        }
    }

    #[test]
    fn addresses_lead_to_the_chat_and_hide_it_in_the_report() {
        assert_eq!(chat_page(1, 123_456_789), "https://web.max.ru/123456789");
        assert_eq!(chat_page(1, REMINDER as u64), "https://web.max.ru");
        assert_eq!(place(&chat_page(0, 123_456_789)), "web.vk.me/convo/*");
        assert_eq!(place("https://id.vk.ru/auth?token=SECRET#x"), "id.vk.ru/auth");
    }

    #[test]
    fn the_loader_inside_the_exe_works() {
        let l = loader().unwrap();
        assert!(l.version().is_none_or(|v| v.contains('.')));
    }
}
