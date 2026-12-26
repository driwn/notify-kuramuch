//! A trial before the cat gets his own window: VK and MAX are opened in the engine that comes with
//! Windows, the owner signs in, and the program shows whether it sees messages and answers. It only
//! listens to what the pages receive; the report has no names, texts, keys or ids.
#![windows_subsystem = "windows"]
mod machine;
mod record;
mod wire;

use record::{place, Record, Talk};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    time::Instant,
};
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    core::{s, w, Interface, Result, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{Com::*, LibraryLoader::*, WinRT::EventRegistrationToken},
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
};

const BAR: i32 = 198;
const HIDE_SECONDS: u32 = 120;
const NAMES: [&str; 2] = ["VK", "MAX"];
/// Smaller pages lose their buttons: the sign-in page of MAX does not scroll.
const ROOM: (f64, f64) = (1000.0, 760.0);
/// Signs of life of MAX that say nothing: ping, statistics, waiting for the QR code.
const NOISE: [i64; 4] = [1, 5, 288, 289];
/// Versions of VK: the light ones first. The last word of the report on memory is about these names.
const VERSIONS: [(&str, &str); 3] = [("мессенджер", "https://web.vk.me"), ("мобильный", "https://m.vk.ru/mail"), ("обычный", "https://vk.ru/im")];
/// The first row shows pages, the second one makes marks. The number is the width.
const BUTTONS: [(&str, i32); 9] = [
    ("VK мессенджер", 130),
    ("VK мобильный", 130),
    ("VK обычный", 120),
    ("MAX", 70),
    ("Обновить", 100),
    ("Мне написали", 130),
    ("Я ответил(а)", 130),
    ("Спрятать на 2 минуты", 180),
    ("Скопировать отчёт", 160),
];
const FIRST_ROW: usize = 5;
const HELP: &str = "1. Войдите в «VK мессенджер» и в «MAX». Пусть вам напишут в оба, потом ответьте: числа ниже должны вырасти.\n\
2. Нажмите «Спрятать на 2 минуты», пусть напишут ещё раз.   3. То же самое для «VK мобильный» и «VK обычный».\n\
4. Нажмите «Скопировать отчёт» и пришлите его.";
const TIMER: usize = 1;

struct Request {
    place: String,
    kind: String,
}

#[derive(Default)]
struct Site {
    controller: Option<ICoreWebView2Controller>,
    view: Option<ICoreWebView2>,
    /// By session and request id.
    requests: HashMap<String, Request>,
    /// Answers that never end, like event streams, are not seen; their number shows it.
    unfinished: u32,
    /// Addresses of requests that have no answer yet, to name the ones that fail.
    asked: HashMap<String, String>,
    failures: u32,
}

/// What was seen while one version of VK was open.
#[derive(Default)]
struct Usage {
    last: f64,
    most: f64,
    seconds: u32,
    caught: u32,
    answered: u32,
}

struct App {
    hwnd: HWND,
    help: HWND,
    status: HWND,
    buttons: Vec<HWND>,
    sites: [Site; 2],
    urls: [String; 2],
    shown: usize,
    record: Record,
    started: Instant,
    hidden: bool,
    engine: String,
    /// Kept for as long as the pages live.
    environment: Option<ICoreWebView2Environment>,
    browser: u32,
    peak: (u32, f64, f64),
    /// Which VK is open, and when it was opened.
    version: usize,
    opened: Instant,
    /// Memory of all windows together by version of VK, on the screen and hidden.
    usage: BTreeMap<(usize, bool), Usage>,
    note: String,
    /// For tests without a person: seconds to live and the file for the report.
    auto: Option<(u64, PathBuf)>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Nothing that may call back into the window is done inside.
fn with<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)))
}

fn note(line: &str) {
    let time = machine::clock();
    with(|a| {
        let place = if a.hidden { "[спрятано] " } else { "" };
        a.record.note(&time, &format!("{place}{line}"));
    });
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

/// Data of one site, from any of its ways.
fn arrived(site: usize, place: &str, live: bool, body: &str) {
    let Some(found) = with(|a| a.record.arrived(site, place, live, body)) else { return };
    tell(site, live, found, body.len());
}

fn tell(site: usize, live: bool, (name, talks): (String, Vec<Talk>), size: usize) {
    for t in &talks {
        with(|a| {
            let u = a.usage.entry((a.version, a.hidden)).or_default();
            if site == 0 {
                u.caught += (*t == Talk::Incoming) as u32;
                u.answered += (*t == Talk::Outgoing) as u32;
            }
        });
        let what = match t {
            Talk::Incoming => "ВХОДЯЩЕЕ сообщение",
            Talk::Outgoing => "ОТВЕТ (исходящее)",
            Talk::Unclear => "сообщение, направление неясно",
        };
        note(&format!("{}: {what}, {name}", NAMES[site]));
    }
    if live && talks.is_empty() {
        note(&format!("{}: {name}, {size} байт", NAMES[site]));
    }
}

fn event(site: usize, view: &ICoreWebView2, name: &str, session: &str, e: Value) {
    let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
    let key = format!("{session}/{}", text(&e["requestId"]));
    match name {
        "Network.requestWillBeSent" => {
            let to = place(&text(&e["request"]["url"]));
            with(|a| a.sites[site].asked.insert(key, to));
        }
        "Network.responseReceived" => {
            let kind = text(&e["type"]);
            let status = e["response"]["status"].as_i64().unwrap_or(0);
            if kind == "Document" || status >= 400 {
                failed(site, status >= 400, &format!("{kind} {status} {}", place(&text(&e["response"]["url"]))));
            }
            if !matches!(kind.as_str(), "XHR" | "Fetch" | "EventSource") {
                return;
            }
            let r = &e["response"];
            let request = Request { place: place(&text(&r["url"])), kind: format!("{kind} {} {}", r["status"], text(&r["mimeType"])) };
            with(|a| {
                a.sites[site].unfinished += 1;
                a.sites[site].requests.insert(key, request);
            });
        }
        "Network.loadingFinished" => {
            with(|a| a.sites[site].asked.remove(&key));
            let Some(Some(request)) = with(|a| a.sites[site].requests.remove(&key)) else { return };
            with(|a| a.sites[site].unfinished -= 1);
            if e["encodedDataLength"].as_f64().unwrap_or(0.0) > 6e6 {
                return;
            }
            let id = json!({ "requestId": e["requestId"] });
            call(view, session, "Network.getResponseBody", id, move |answer| {
                let body = text(&answer["body"]);
                let body = if answer["base64Encoded"] == true { String::from_utf8(machine::from_base64(&body)).unwrap_or_default() } else { body };
                arrived(site, &format!("{} ({})", request.place, request.kind), false, &body);
            });
        }
        "Network.loadingFailed" => {
            let to = with(|a| a.sites[site].asked.remove(&key)).flatten().unwrap_or_default();
            if e["canceled"] != true {
                failed(site, true, &format!("{} {} {to}", text(&e["type"]), text(&e["errorText"])));
            }
            with(|a| a.sites[site].requests.remove(&key).map(|_| a.sites[site].unfinished -= 1));
        }
        "Network.eventSourceMessageReceived" => arrived(site, "event stream", true, &text(&e["data"])),
        "Network.webSocketCreated" => {
            let to = place(&text(&e["url"]));
            note(&format!("{}: открыт сокет {to}", NAMES[site]));
            with(|a| a.sites[site].requests.insert(key, Request { place: to, kind: "socket".into() }));
        }
        "Network.webSocketClosed" => {
            with(|a| a.sites[site].requests.remove(&key));
            note(&format!("{}: сокет закрыт", NAMES[site]));
        }
        "Network.webSocketFrameReceived" | "Network.webSocketFrameSent" => {
            let to = with(|a| a.sites[site].requests.get(&key).map(|r| r.place.clone())).flatten().unwrap_or_else(|| "socket".into());
            let way = if name.ends_with("Sent") { "отправлено" } else { "получено" };
            let data = text(&e["response"]["payloadData"]);
            if e["response"]["opcode"] == 2 {
                let raw = machine::from_base64(&data);
                let head: Vec<String> = raw.iter().take(8).map(|b| format!("{b:02X}")).collect();
                if let Some(v) = wire::frame(&raw) {
                    let quiet = v["opcode"].as_i64().is_some_and(|c| NOISE.contains(&c));
                    let known = with(|a| (a.record.country.clone(), a.record.me.is_some()));
                    let Some(found) = with(|a| a.record.read(site, &format!("{to} {way}"), true, Some(v), raw.len())) else { return };
                    if !quiet || !found.1.is_empty() {
                        tell(site, true, found, raw.len());
                    }
                    let now = with(|a| (a.record.country.clone(), a.record.me.is_some()));
                    if now != known {
                        let (country, me) = now.unwrap_or_default();
                        note(&format!("MAX видит страну {country}, вход {}", if me { "выполнен" } else { "ещё не выполнен" }));
                    }
                    return;
                }
                match String::from_utf8(raw.clone()) {
                    Ok(s) if s.contains('{') => arrived(site, &format!("{to} {way}, двоичное"), true, &s),
                    _ => note(&format!("{}: {to} {way}, двоичное, {} байт, начало {}", NAMES[site], raw.len(), head.join(" "))),
                }
            } else {
                arrived(site, &format!("{to} {way}"), true, &data);
            }
        }
        "Target.attachedToTarget" => {
            let (id, info) = (text(&e["sessionId"]), &e["targetInfo"]);
            note(&format!("{}: фоновая часть страницы {} {}", NAMES[site], text(&info["type"]), place(&text(&info["url"]))));
            call(view, &id, "Network.enable", json!({}), |_| {});
        }
        _ => {}
    }
}

/// Pages that came and requests that did not, the first of them.
fn failed(site: usize, bad: bool, what: &str) {
    let count = with(|a| {
        a.sites[site].failures += bad as u32;
        a.sites[site].failures
    });
    if !bad || count.is_some_and(|n| n <= 40) {
        note(&format!("{}: {} {what}", NAMES[site], if bad { "НЕ ЗАГРУЗИЛОСЬ" } else { "страница" }));
    }
}

fn listen(site: usize, view: &ICoreWebView2) -> Result<()> {
    let names = [
        "Network.requestWillBeSent",
        "Network.responseReceived",
        "Network.loadingFinished",
        "Network.loadingFailed",
        "Network.eventSourceMessageReceived",
        "Network.webSocketCreated",
        "Network.webSocketClosed",
        "Network.webSocketFrameReceived",
        "Network.webSocketFrameSent",
        "Target.attachedToTarget",
    ];
    for name in names {
        let me = view.clone();
        let handler = DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let json = taken(|p| unsafe { args.ParameterObjectAsJson(p) });
            let session = args.cast::<ICoreWebView2DevToolsProtocolEventReceivedEventArgs2>().map(|a| taken(|p| unsafe { a.SessionId(p) }));
            event(site, &me, name, &session.unwrap_or_default(), serde_json::from_str(&json).unwrap_or_default());
            Ok(())
        }));
        let mut token = EventRegistrationToken::default();
        unsafe { view.GetDevToolsProtocolEventReceiver(&HSTRING::from(name))?.add_DevToolsProtocolEventReceived(&handler, &mut token)? };
    }
    call(view, "", "Network.enable", json!({ "maxTotalBufferSize": 20_000_000, "maxResourceBufferSize": 8_000_000 }), |_| {});
    call(view, "", "Target.setAutoAttach", json!({ "autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true }), |_| {});
    Ok(())
}

fn ready(site: usize, controller: ICoreWebView2Controller) -> Result<()> {
    unsafe {
        let view = controller.CoreWebView2()?;
        // No notifications from here: showing messages is the cat's work.
        let deny = PermissionRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
            args.PermissionKind(&mut kind)?;
            if kind == COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS {
                args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                note(&format!("{}: сайт просил показывать уведомления, отказано", NAMES[site]));
            }
            Ok(())
        }));
        let mut token = EventRegistrationToken::default();
        view.add_PermissionRequested(&deny, &mut token)?;
        listen(site, &view)?;
        let url = with(|a| {
            let _ = view.BrowserProcessId(&mut a.browser);
            a.sites[site].view = Some(view.clone());
            a.sites[site].controller = Some(controller.clone());
            a.urls[site].clone()
        });
        view.Navigate(&HSTRING::from(url.unwrap_or_default()))?;
    }
    arrange();
    Ok(())
}

/// Sizes and visibility of everything in the window.
fn arrange() {
    let Some((hwnd, help, status, buttons, controllers, shown, hidden)) = with(|a| {
        let c: Vec<_> = a.sites.iter().map(|s| s.controller.clone()).collect();
        (a.hwnd, a.help, a.status, a.buttons.clone(), c, a.shown, a.hidden)
    }) else {
        return;
    };
    unsafe {
        let scale = |v: i32| v * GetDpiForWindow(hwnd) as i32 / 96;
        let mut r = RECT::default();
        let _ = GetClientRect(hwnd, &mut r);
        let _ = MoveWindow(help, scale(12), scale(8), r.right - scale(24), scale(64), true);
        let mut x = scale(12);
        for (i, b) in buttons.iter().enumerate() {
            if i == FIRST_ROW {
                x = scale(12);
            }
            let w = scale(BUTTONS[i].1);
            let _ = MoveWindow(*b, x, scale(if i < FIRST_ROW { 76 } else { 114 }), w, scale(32), true);
            x += w + scale(8);
        }
        let _ = MoveWindow(status, scale(12), scale(153), r.right - scale(24), scale(42), true);
        let area = RECT { top: scale(BAR), ..r };
        for (i, c) in controllers.into_iter().enumerate() {
            let Some(c) = c else { continue };
            let _ = c.SetBounds(area);
            let units = |v: i32| v as f64 * 96.0 / GetDpiForWindow(hwnd).max(1) as f64;
            let fit = (units(area.right - area.left) / ROOM.0).min(units(area.bottom - area.top) / ROOM.1);
            let _ = c.SetZoomFactor(fit.clamp(0.4, 1.0));
            let _ = c.SetIsVisible(i == shown && !hidden);
            // Nobody looks at it: caches may go, scripts go on.
            if let Ok(v) = c.CoreWebView2().and_then(|v| v.cast::<ICoreWebView2_19>()) {
                let low = i != shown || hidden;
                let level = if low { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW } else { COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL };
                let _ = v.SetMemoryUsageTargetLevel(level);
            }
        }
    }
}

fn show_vk(version: usize) {
    let view = with(|a| {
        a.shown = 0;
        let other = a.version != version;
        (a.version, a.opened) = (version, if other { Instant::now() } else { a.opened });
        a.sites[0].view.clone().filter(|_| other)
    });
    arrange();
    if let Some(Some(v)) = view {
        note(&format!("=== открываю VK {}", VERSIONS[version].0));
        let _ = unsafe { v.Navigate(&HSTRING::from(VERSIONS[version].1)) };
    }
}

fn hide(on: bool) {
    note(if on { "окно спрятано" } else { "окно снова на экране" });
    let hwnd = with(|a| {
        a.hidden = on;
        a.hwnd
    });
    arrange();
    let Some(hwnd) = hwnd else { return };
    unsafe {
        let _ = ShowWindow(hwnd, if on { SW_HIDE } else { SW_SHOW });
        if on {
            SetTimer(hwnd, TIMER + 1, HIDE_SECONDS * 1000, None);
        } else {
            let _ = KillTimer(hwnd, TIMER + 1);
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

fn report() -> String {
    let addresses: Vec<String> = with(|a| a.sites.iter().map(|s| s.view.clone()).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|v| v.map_or("не открыт".into(), |v| place(&taken(|p| unsafe { v.Source(p) }))))
        .collect();
    with(|a| {
        let mut out = format!("Проба окна Курамыча {}\n{}\nДвижок {}\n", env!("CARGO_PKG_VERSION"), machine::about(), a.engine);
        out += &format!("Работаю {} мин. Память окон сейчас/наибольшая: ", a.started.elapsed().as_secs() / 60);
        let (n, ram, all) = machine::memory(a.browser);
        out += &format!("{ram:.0} МБ в {n} процессах (выделено {all:.0}) / {:.0} МБ в {} (выделено {:.0})\n", a.peak.1, a.peak.0, a.peak.2);
        for (i, address) in addresses.iter().enumerate() {
            out += &format!(
                "{}: {address}, входящих {}, ответов {}, незаконченных запросов {}\n",
                NAMES[i], a.record.incoming[i], a.record.outgoing[i], a.sites[i].unfinished
            );
        }
        out += &format!("Страна по мнению MAX: {}\n", if a.record.country.is_empty() { "неизвестна" } else { &a.record.country });
        out += "Память всех окон вместе по версиям VK:\n";
        for ((version, hidden), Usage { last, most, seconds, caught, answered }) in &a.usage {
            let place = if *hidden { "спрятан" } else { "на экране" };
            let name = VERSIONS[*version].0;
            out += &format!("  {name}, {place}: {last:.0} МБ, наибольшая {most:.0}, замер {seconds} с, поймано {caught}, ответов {answered}\n");
        }
        out += "\nХод событий:\n";
        for line in &a.record.timeline {
            out += &format!("{line}\n");
        }
        out += "\nЧто приходило:\n";
        for (name, e) in &a.record.seen {
            out += &format!("{name}: {} раз, {} КБ\n", e.count, e.bytes / 1024);
            for s in &e.samples {
                out += &format!("    {s}\n");
            }
        }
        out
    })
    .unwrap_or_default()
}

fn copy_report() {
    let text = report();
    let mut file = std::env::current_exe().unwrap_or_default();
    file.set_file_name("proba-otchet.txt");
    let saved = std::fs::write(&file, &text).is_ok();
    let hwnd = with(|a| a.hwnd).unwrap_or_default();
    let copied = machine::copy(hwnd, &text);
    let words = match (copied, saved) {
        (true, true) => format!("Отчёт скопирован, вставьте его в сообщение (Ctrl+V). Он же лежит в файле {}", file.display()),
        (true, false) => "Отчёт скопирован, вставьте его в сообщение (Ctrl+V).".into(),
        (false, true) => format!("Скопировать не вышло, пришлите файл {}", file.display()),
        _ => "Не получилось ни скопировать, ни сохранить отчёт.".into(),
    };
    with(|a| a.note = words);
    tick();
}

fn tick() {
    let Some((status, text, late)) = with(|a| {
        let now = machine::memory(a.browser);
        if now.1 > a.peak.1 {
            a.peak = now;
        }
        // The page needs some time to load, and the previous one to go away.
        if a.opened.elapsed().as_secs() >= 20 {
            let u = a.usage.entry((a.version, a.hidden)).or_default();
            (u.last, u.most, u.seconds) = (now.1, u.most.max(now.1), u.seconds + 2);
        }
        let mut parts = Vec::new();
        for (i, name) in NAMES.iter().enumerate() {
            parts.push(format!("{name}: сообщений поймано {}, ответов {}", a.record.incoming[i], a.record.outgoing[i]));
        }
        let text = format!("{}.   Память: {:.0} МБ.\n{}", parts.join(".   "), now.1, a.note);
        (a.status, text, a.auto.as_ref().is_some_and(|(s, _)| a.started.elapsed().as_secs() >= *s))
    }) else {
        return;
    };
    let _ = unsafe { SetWindowTextW(status, &HSTRING::from(text)) };
    if late {
        let text = report();
        if let Some(Some((_, file))) = with(|a| a.auto.take()) {
            let _ = std::fs::write(file, text);
        }
        let _ = with(|a| a.hwnd).map(|h| unsafe { DestroyWindow(h) });
    }
}

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_SIZE => arrange(),
            WM_COMMAND => match wp.0 & 0xFFFF {
                i @ 100..=102 => show_vk(i - 100),
                103 => {
                    with(|a| a.shown = 1);
                    arrange();
                }
                104 => {
                    note("=== нажато «Обновить»");
                    let view = with(|a| a.sites[a.shown].view.clone()).flatten();
                    if let Some(v) = view {
                        let _ = v.Reload();
                    }
                }
                105 => {
                    note("=== нажато «Мне написали»");
                    with(|a| a.note = "Отметил: вам написали.".into());
                    tick();
                }
                106 => {
                    note("=== нажато «Я ответил(а)»");
                    with(|a| a.note = "Отметил: вы ответили.".into());
                    tick();
                }
                107 => hide(true),
                108 => copy_report(),
                _ => {}
            },
            WM_TIMER if wp.0 == TIMER => tick(),
            WM_TIMER => {
                with(|a| a.note = "Окно вернулось. Теперь можно скопировать отчёт.".into());
                hide(false);
            }
            WM_CTLCOLORSTATIC => {
                SetBkMode(HDC(wp.0 as *mut _), TRANSPARENT);
                return LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize);
            }
            WM_DPICHANGED => {
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER);
            }
            WM_DESTROY => {
                let old = APP.with(|a| a.borrow_mut().take());
                for c in old.iter().flat_map(|a| &a.sites).filter_map(|s| s.controller.clone()) {
                    let _ = c.Close();
                }
                PostQuitMessage(0);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    LRESULT(0)
}

fn complain(text: &str) {
    unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Проба окна Курамыча"), MB_OK | MB_ICONERROR | MB_SETFOREGROUND) };
}

type Create = unsafe extern "system" fn(PCWSTR, PCWSTR, *mut core::ffi::c_void, *mut core::ffi::c_void) -> windows::core::HRESULT;

/// Starts the engine. Its loader is a small file of Microsoft kept inside this exe.
/// `flags` are only for tests: the engine does not start for an administrator without a desktop.
fn engine(folder: &std::path::Path, flags: Option<String>) -> std::result::Result<(), String> {
    std::fs::create_dir_all(folder).map_err(|e| format!("Не могу создать папку: {e}"))?;
    let file = folder.join("WebView2Loader.dll");
    let bytes = include_bytes!("../WebView2Loader.dll");
    if std::fs::read(&file).ok().as_deref() != Some(bytes) {
        std::fs::write(&file, bytes).map_err(|e| format!("Не могу записать файл: {e}"))?;
    }
    let done = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(|result, env| {
        let Some(env) = env.filter(|_| result.is_ok()) else {
            complain("Движок не запустился. Сфотографируйте это окно и пришлите мне.");
            return Ok(());
        };
        let version = taken(|p| unsafe { env.BrowserVersionString(p) });
        let hwnd = with(|a| {
            a.engine = version;
            a.environment = Some(env.clone());
            a.hwnd
        });
        for (site, name) in NAMES.iter().enumerate() {
            let made = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
                match controller.filter(|_| result.is_ok()) {
                    Some(c) => {
                        if let Err(e) = ready(site, c) {
                            note(&format!("{name}: не подключился к странице, {e}"));
                        }
                    }
                    None => note(&format!("{name}: окно не создано {result:?}")),
                }
                Ok(())
            }));
            note(&format!("{name}: открываю"));
            if let Err(e) = unsafe { env.CreateCoreWebView2Controller(hwnd.unwrap_or_default(), &made) } {
                note(&format!("{name}: окно не создано, {e}"));
            }
        }
        Ok(())
    }));
    let options = flags.map(|f| {
        let o = CoreWebView2EnvironmentOptions::default();
        unsafe { o.set_additional_browser_arguments(f) };
        ICoreWebView2EnvironmentOptions::from(o)
    });
    unsafe {
        let dll = LoadLibraryW(&HSTRING::from(file.as_os_str())).map_err(|e| e.to_string())?;
        let create = GetProcAddress(dll, s!("CreateCoreWebView2EnvironmentWithOptions")).ok_or("В загрузчике нет нужной функции")?;
        let create: Create = std::mem::transmute(create);
        create(PCWSTR::null(), PCWSTR(HSTRING::from(folder.join("web").as_os_str()).as_ptr()), options.as_ref().map_or(std::ptr::null_mut(), |o| o.as_raw()), done.as_raw()).ok().map_err(|e| {
            format!("В Windows нет движка WebView2 ({:08X}).\n\nСкачайте «Evergreen Bootstrapper» на странице developer.microsoft.com/microsoft-edge/webview2, установите и запустите пробу снова.", e.code().0)
        })
    }
}

fn window(shown: bool) -> Result<HWND> {
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hInstance: instance.into(),
            lpszClassName: w!("KuramychProbe"),
            lpfnWndProc: Some(proc),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            ..Default::default()
        };
        RegisterClassW(&class);
        let scale = GetDpiForSystem() as i32;
        let mut work = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut work).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let size = ((1120 * scale / 96).min(work.right - work.left), (960 * scale / 96).min(work.bottom - work.top));
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("KuramychProbe"),
            w!("Проба окна Курамыча"),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            work.left + (work.right - work.left - size.0) / 2,
            work.top + (work.bottom - work.top - size.1) / 2,
            size.0,
            size.1,
            None,
            None,
            instance,
            None,
        )?;
        let font = CreateFontW(-15 * scale / 96, 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, w!("Segoe UI"));
        let child = |class: PCWSTR, text: &str, id: usize| -> Result<HWND> {
            let menu = HMENU(id as *mut _);
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), class, &HSTRING::from(text), WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, hwnd, menu, instance, None)?;
            SendMessageW(h, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
            Ok(h)
        };
        let help = child(w!("STATIC"), HELP, 0)?;
        let status = child(w!("STATIC"), "Открываю…", 0)?;
        let buttons = BUTTONS.iter().enumerate().map(|(i, (t, _))| child(w!("BUTTON"), t, 100 + i)).collect::<Result<Vec<_>>>()?;
        with(|a| (a.hwnd, a.help, a.status, a.buttons) = (hwnd, help, status, buttons));
        SetTimer(hwnd, TIMER, 2000, None);
        let _ = ShowWindow(hwnd, if shown { SW_SHOW } else { SW_HIDE });
        Ok(hwnd)
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let after = |key: &str| args.iter().position(|a| a == key).and_then(|i| args.get(i + 1)).cloned();
    let folder =
        after("--data").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Kotik"));
    let auto = after("--auto").and_then(|s| Some((s.parse().ok()?, PathBuf::from(after("--out")?))));
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let app = App {
        hwnd: HWND::default(),
        help: HWND::default(),
        status: HWND::default(),
        buttons: Vec::new(),
        sites: Default::default(),
        urls: [after("--vk").unwrap_or(VERSIONS[0].1.into()), after("--max").unwrap_or("https://web.max.ru".into())],
        shown: 0,
        record: Record::default(),
        started: Instant::now(),
        hidden: args.iter().any(|a| a == "--hidden"),
        engine: String::new(),
        environment: None,
        browser: 0,
        peak: (0, 0.0, 0.0),
        version: 0,
        opened: Instant::now(),
        usage: BTreeMap::new(),
        note: "Отчёт без имён, текстов и паролей: только устройство данных.".into(),
        auto,
    };
    let shown = !app.hidden;
    APP.with(|a| *a.borrow_mut() = Some(app));
    if let Err(e) = window(shown) {
        return complain(&format!("Окно не открылось: {e}"));
    }
    if let Err(e) = engine(&folder, after("--engine")) {
        return complain(&e);
    }
    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
