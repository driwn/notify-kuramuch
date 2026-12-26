//! The settings window. Everything typed is checked against Mail.ru and VK before it is saved.
use crate::{
    browser, community, mail,
    settings::{log, Settings},
    text::unix_now,
};
use std::{cell::RefCell, ffi::c_void, mem::size_of, sync::OnceLock};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{ApplicationInstallationAndServicing::*, SystemInformation::GetSystemDirectoryW, Threading::*},
        UI::{HiDpi::GetDpiForSystem, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
};

/// Sent to the cat's window with a boxed Settings in lParam.
pub const WM_SETTINGS: u32 = WM_APP + 2;
/// Sent to the dialog by its background threads with a boxed Outcome in lParam.
const WM_OUTCOME: u32 = WM_APP + 3;

const SAVE: i32 = 1; // IDOK, so that Enter works
const CANCEL: i32 = 2; // IDCANCEL, so that Esc works
const POINT: i32 = 10;
const MAIL: i32 = 11;
const MAIL_PASSWORD: i32 = 12;
const MAIL_HELP: i32 = 13;
const VK_KEY: i32 = 14;
const VK_HELP: i32 = 15;
const OWNER: i32 = 16;
const PERSONAL: i32 = 17;
const BROWSER: i32 = 18;
const SETUP: i32 = 19;
const RESTORE: i32 = 20;
const STATUS: i32 = 21;

const EM_SETCUEBANNER: u32 = 0x1501;
const BM_GETCHECK: u32 = 0xF0;
const BM_SETCHECK: u32 = 0xF1;
const SS_NOPREFIX: u32 = 0x80;

struct Dialog {
    hwnd: HWND,
    owner: HWND,
    old: Settings,
    fonts: [HFONT; 2],
    /// Waiting for the test message to a personal page.
    testing: bool,
}

struct Outcome {
    text: String,
    save: Option<Settings>,
    testing: bool,
}

thread_local!(static DIALOG: RefCell<Option<Dialog>> = const { RefCell::new(None) });

fn dialog<R>(f: impl FnOnce(&mut Dialog) -> R) -> Option<R> {
    DIALOG.with(|d| d.try_borrow_mut().ok().and_then(|mut d| d.as_mut().map(f)))
}

pub fn window() -> Option<HWND> {
    dialog(|d| d.hwnd)
}

/// A personal message has arrived: if the user was testing the setup, it works.
pub fn caught() {
    if let Some(hwnd) = dialog(|d| std::mem::take(&mut d.testing).then_some(d.hwnd)).flatten() {
        say(hwnd, "Поймал! Личка VK работает.");
    }
}

fn item(hwnd: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(hwnd, id) }.unwrap_or_default()
}

fn read(hwnd: HWND, id: i32) -> String {
    let mut buf = [0u16; 1024];
    let n = unsafe { GetWindowTextW(item(hwnd, id), &mut buf) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n]).trim().to_owned()
}

fn say(hwnd: HWND, text: &str) {
    let _ = unsafe { SetWindowTextW(item(hwnd, STATUS), &HSTRING::from(text)) };
}

fn checked(hwnd: HWND, id: i32) -> bool {
    unsafe { SendMessageW(item(hwnd, id), BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == 1 }
}

fn busy(hwnd: HWND, on: bool) {
    for id in [SAVE, SETUP, RESTORE] {
        let _ = unsafe { EnableWindow(item(hwnd, id), !on) };
    }
}

fn chosen_browser(hwnd: HWND) -> &'static browser::Browser {
    let i = unsafe { SendMessageW(item(hwnd, BROWSER), CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 };
    browser::ALL.get(i as usize).unwrap_or(&browser::ALL[0])
}

/// The modern look of controls, for windows created while this value lives. There is no resource
/// compiler in the toolchain, so the manifest is borrowed from shell32.dll.
///
/// It must be switched off before the window procedure returns: Windows kills a program that leaves
/// it on (0xC015000F).
struct ModernControls(Option<usize>);

impl ModernControls {
    fn on() -> Self {
        static CONTEXT: OnceLock<Option<usize>> = OnceLock::new();
        let context = CONTEXT.get_or_init(|| unsafe {
            let mut dir = [0u16; 260];
            GetSystemDirectoryW(Some(&mut dir));
            let context = ACTCTXW {
                cbSize: size_of::<ACTCTXW>() as u32,
                dwFlags: 0x4 | 0x8, // assembly directory and resource name are set
                lpSource: w!("shell32.dll"),
                lpAssemblyDirectory: PCWSTR(dir.as_ptr()),
                lpResourceName: PCWSTR(124 as *const u16),
                ..Default::default()
            };
            CreateActCtxW(&context).ok().map(|h| h.0 as usize)
        });
        let mut cookie = 0;
        let done = context.is_some_and(|h| unsafe { ActivateActCtx(HANDLE(h as *mut c_void), &mut cookie) }.is_ok());
        Self(done.then_some(cookie))
    }
}

impl Drop for ModernControls {
    fn drop(&mut self) {
        if let Some(cookie) = self.0 {
            let _ = unsafe { DeactivateActCtx(0, cookie) };
        }
    }
}

pub fn open(owner: HWND, old: Settings) -> Result<HWND> {
    if let Some(hwnd) = window() {
        let _ = unsafe { SetForegroundWindow(hwnd) };
        return Ok(hwnd);
    }
    let _modern = ModernControls::on();
    unsafe {
        let class = w!("KuramychSettings");
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: class,
            hCursor: LoadCursorW(HINSTANCE::default(), IDC_ARROW)?,
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as *mut c_void),
            ..Default::default()
        });
        let k = GetDpiForSystem() as f32 / 96.0;
        let px = |v: i32| (v as f32 * k).round() as i32;
        let style = WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN;
        let mut r = RECT { left: 0, top: 0, right: px(480), bottom: px(478) };
        AdjustWindowRectEx(&mut r, style, false, WS_EX_CONTROLPARENT)?;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        let (x, y) = ((GetSystemMetrics(SM_CXSCREEN) - w) / 2, (GetSystemMetrics(SM_CYSCREEN) - h) / 2);
        let title = w!("Мистер Курамыч: настройки");
        let hwnd = CreateWindowExW(WS_EX_CONTROLPARENT, class, title, style, x, y.max(0), w, h, owner, HMENU::default(), HINSTANCE::default(), None)?;

        let font = |weight| CreateFontW(-px(12), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, w!("Segoe UI"));
        let fonts = [font(400), font(600)];
        let put = |class: PCWSTR, text: &str, style: u32, edge: bool, (x, y, w, h): (i32, i32, i32, i32), id: i32| -> Result<HWND> {
            let ex = if edge { WS_EX_CLIENTEDGE } else { WINDOW_EX_STYLE(0) };
            let style = WINDOW_STYLE(style) | WS_CHILD | WS_VISIBLE;
            let menu = HMENU(id as isize as *mut c_void);
            let c = CreateWindowExW(ex, class, &HSTRING::from(text), style, px(x), px(y), px(w), px(h), hwnd, menu, HINSTANCE::default(), None)?;
            SendMessageW(c, WM_SETFONT, WPARAM(fonts[0].0 as usize), LPARAM(1));
            Ok(c)
        };
        let label = |text: &str, x: i32, y: i32, w: i32| put(w!("STATIC"), text, 0, false, (x, y, w, 18), 0);
        let head = |text: &str, y: i32| -> Result<()> {
            let c = label(text, 16, y, 440)?;
            SendMessageW(c, WM_SETFONT, WPARAM(fonts[1].0 as usize), LPARAM(1));
            Ok(())
        };
        let field = |name: &str, y: i32, w: i32, id: i32, text: &str, hint: &str, secret: bool| -> Result<()> {
            label(name, 16, y + 3, 140)?;
            let style = WS_TABSTOP.0 | (ES_AUTOHSCROLL | if secret { ES_PASSWORD } else { 0 }) as u32;
            let c = put(w!("EDIT"), text, style, true, (160, y, w, 23), id)?;
            SendMessageW(c, EM_SETCUEBANNER, WPARAM(1), LPARAM(HSTRING::from(hint).as_ptr() as isize));
            Ok(())
        };
        let button = |text: &str, (x, y, w): (i32, i32, i32), id: i32, main: bool| {
            let kind = if main { BS_DEFPUSHBUTTON } else { BS_PUSHBUTTON };
            put(w!("BUTTON"), text, WS_TABSTOP.0 | kind as u32, false, (x, y, w, 26), id)
        };
        field("Название точки", 14, 304, POINT, &old.point, "например, Ленина 5", false)?;

        head("Почта Mail.ru", 50)?;
        field("Адрес", 72, 304, MAIL, old.mail.as_ref().map_or("", |m| &m.address), "пусто, если почта не нужна", false)?;
        field("Пароль приложения", 102, 200, MAIL_PASSWORD, "", if old.mail.is_some() { "сохранён" } else { "" }, true)?;
        button("Где взять?", (368, 101, 96), MAIL_HELP, false)?;

        head("Сообщество VK", 140)?;
        field("Ключ доступа", 162, 200, VK_KEY, "", if old.community.is_some() { "сохранён, «-» отключит" } else { "" }, true)?;
        button("Где взять?", (368, 161, 96), VK_HELP, false)?;
        field("Страница владельца", 192, 304, OWNER, &old.owner_page, "vk.com/…, писать ему, если долго не отвечают", false)?;

        head("Личка VK", 230)?;
        let c = put(w!("BUTTON"), "Следить через браузер", WS_TABSTOP.0 | BS_AUTOCHECKBOX as u32, false, (160, 252, 170, 20), PERSONAL)?;
        SendMessageW(c, BM_SETCHECK, WPARAM(old.personal as usize), LPARAM(0));
        let list = put(w!("COMBOBOX"), "", WS_TABSTOP.0 | WS_VSCROLL.0 | CBS_DROPDOWNLIST as u32, false, (336, 250, 128, 200), BROWSER)?;
        for (i, b) in browser::ALL.iter().enumerate() {
            SendMessageW(list, CB_ADDSTRING, WPARAM(0), LPARAM(HSTRING::from(b.name).as_ptr() as isize));
            if b.id == old.browser {
                SendMessageW(list, CB_SETCURSEL, WPARAM(i), LPARAM(0));
            }
        }
        button("Настроить личку", (160, 282, 150), SETUP, false)?;
        button("Вернуть как было", (314, 282, 150), RESTORE, false)?;

        put(w!("STATIC"), "", SS_NOPREFIX, false, (16, 326, 448, 96), STATUS)?;
        button("Проверить и сохранить", (194, 436, 170), SAVE, true)?;
        button("Отмена", (370, 436, 94), CANCEL, false)?;

        DIALOG.with(|d| *d.borrow_mut() = Some(Dialog { hwnd, owner, old, fonts, testing: false }));
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(item(hwnd, POINT));
        Ok(hwnd)
    }
}

/// Runs slow work outside the window's thread and brings the outcome back.
fn work(hwnd: HWND, f: impl FnOnce() -> Outcome + Send + 'static) {
    busy(hwnd, true);
    let window = hwnd.0 as isize;
    std::thread::spawn(move || {
        let outcome = Box::into_raw(Box::new(f()));
        unsafe {
            if PostMessageW(HWND(window as *mut c_void), WM_OUTCOME, WPARAM(0), LPARAM(outcome as isize)).is_err() {
                drop(Box::from_raw(outcome));
            }
        }
    });
}

/// What is typed, over what was saved. Err tells what is missing.
fn draft(hwnd: HWND, old: &Settings) -> std::result::Result<Settings, &'static str> {
    let mut s = old.clone();
    s.point = read(hwnd, POINT);
    s.owner_page = read(hwnd, OWNER);
    s.personal = checked(hwnd, PERSONAL);
    s.browser = chosen_browser(hwnd).id.into();

    let (address, password) = (read(hwnd, MAIL), read(hwnd, MAIL_PASSWORD));
    let same = old.mail.as_ref().filter(|m| m.address.eq_ignore_ascii_case(&address));
    s.mail = match (address.is_empty(), password.is_empty(), same) {
        (true, ..) => None,
        (_, false, _) => Some(mail::Account { address, password, since: same.map_or_else(unix_now, |m| m.since) }),
        (_, true, Some(m)) => Some(m.clone()),
        (_, true, None) => return Err("Введите пароль приложения для почты."),
    };
    let token = read(hwnd, VK_KEY);
    if token == "-" {
        (s.community, s.owner_page) = (None, String::new());
    } else if !token.is_empty() {
        s.community = Some(community::Account { token, owner: 0, since: unix_now() });
    }
    if !s.owner_page.is_empty() && s.community.is_none() {
        return Err("Чтобы писать владельцу, нужен ключ сообщества VK.");
    }
    Ok(s)
}

/// Logs in everywhere. Unchanged accounts are checked too: a saved key may have been revoked.
fn verify(mut s: Settings, old: Settings) -> Outcome {
    let mut lines = Vec::new();
    let mut ok = true;
    let mut note = |r: std::result::Result<String, String>| {
        ok &= r.is_ok();
        lines.push(r.map_or_else(|e| format!("✗ {e}"), |t| format!("✓ {t}")));
    };
    if let Some(m) = &s.mail {
        note(mail::check(m).map(|_| "Почта подключена".into()).map_err(|e| format!("Почта: {}", e.text)));
    }
    if let Some(c) = &mut s.community {
        let token = c.token.clone();
        let api = community::Online(&token);
        match community::check(&api) {
            Ok(name) => {
                note(Ok(format!("Сообщество «{name}» подключено")));
                let before = old.community.as_ref();
                if s.owner_page.is_empty() {
                    c.owner = 0;
                } else {
                    let greet = |owner: i64| {
                        let known = before.is_some_and(|b| b.owner == owner && b.token == token);
                        let hello = "Мистер Курамыч подключён. Напишу сюда, если заказчику долго не отвечают.";
                        if known {
                            Ok(owner)
                        } else {
                            community::alert(&api, owner, unix_now(), hello).map(|_| owner)
                        }
                    };
                    match community::owner_id(&api, &s.owner_page).and_then(greet) {
                        Ok(owner) => {
                            c.owner = owner;
                            note(Ok("Владельцу буду писать в VK".into()));
                        }
                        Err(e) => note(Err(format!("Владелец: {}", e.text))),
                    }
                }
            }
            Err(e) => note(Err(format!("Сообщество: {}", e.text))),
        }
    }
    Outcome { text: lines.join("\n"), save: ok.then_some(s), testing: false }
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

fn ask(hwnd: HWND, text: &str) -> bool {
    unsafe { MessageBoxW(hwnd, &HSTRING::from(text), w!("Мистер Курамыч"), MB_YESNO | MB_ICONQUESTION) == IDYES }
}

fn setup(hwnd: HWND) {
    let b = chosen_browser(hwnd);
    let test = "Включите в VK уведомления о сообщениях и напишите себе с другого аккаунта. Жду…";
    if !b.can_be_set_up() {
        b.enable_in_windows();
        dialog(|d| d.testing = true);
        return say(hwnd, &format!("{} я сам настроить не умею: разрешите в нём уведомления только для VK. {test}", b.name));
    }
    let question = format!(
        "Что изменится в «{}»:\n\n• уведомления будут разрешены только VK, от остальных сайтов запрещены;\n• в меню браузера появится надпись «Управляется вашей организацией».\n\nWindows спросит права администратора. Вернуть всё можно кнопкой «Вернуть как было».\n\nПродолжить?",
        b.name
    );
    if ask(hwnd, &question) {
        say(hwnd, "Настраиваю…");
        work(hwnd, move || {
            b.enable_in_windows();
            let done = elevated(&format!("--allow-vk {}", b.id));
            let text = if done {
                format!("Готово. Закройте и снова откройте {}. {test}", b.name)
            } else {
                "Не получилось: нет прав администратора.".into()
            };
            Outcome { text, save: None, testing: done }
        });
    }
}

fn command(hwnd: HWND, id: i32) {
    match id {
        SAVE => {
            let Some(old) = dialog(|d| d.old.clone()) else { return };
            match draft(hwnd, &old) {
                Ok(s) => {
                    say(hwnd, "Проверяю…");
                    work(hwnd, move || verify(s, old));
                }
                Err(e) => say(hwnd, e),
            }
        }
        CANCEL => {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        SETUP => setup(hwnd),
        RESTORE => {
            let b = chosen_browser(hwnd);
            work(hwnd, move || {
                let done = b.can_be_set_up() && elevated(&format!("--restore {}", b.id));
                let text = if done {
                    "Вернул настройки уведомлений браузера как было."
                } else {
                    "Не получилось вернуть настройки браузера."
                };
                Outcome { text: text.into(), save: None, testing: false }
            });
        }
        MAIL_HELP => {
            say(hwnd, "Mail.ru → Настройки → Безопасность → Пароли для внешних приложений → Добавить. Обычный пароль от почты не подойдёт. Открываю справку Mail.ru.");
            unsafe { ShellExecuteW(hwnd, w!("open"), w!("https://help.mail.ru/mail/login/mailer/"), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
        }
        VK_HELP => say(
            hwnd,
            "Сообщество → Управление → Дополнительно → Работа с API → Создать ключ, отметьте «Сообщения сообщества». \
             Чтобы получать тревоги, владелец должен один раз написать сообществу.",
        ),
        _ => {}
    }
}

fn finish(hwnd: HWND, outcome: Outcome) {
    busy(hwnd, false);
    say(hwnd, &outcome.text);
    let Some(owner) = dialog(|d| {
        d.testing = outcome.testing;
        d.owner
    }) else {
        return;
    };
    if let Some(s) = outcome.save {
        let boxed = Box::into_raw(Box::new(s));
        unsafe {
            if PostMessageW(owner, WM_SETTINGS, WPARAM(0), LPARAM(boxed as isize)).is_err() {
                drop(Box::from_raw(boxed));
                log("settings window: the cat is gone");
            }
            let _ = DestroyWindow(hwnd);
        }
    }
}

extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COMMAND if (wp.0 >> 16) as u32 == BN_CLICKED => command(hwnd, (wp.0 & 0xFFFF) as i32),
        WM_OUTCOME => finish(hwnd, *unsafe { Box::from_raw(lp.0 as *mut Outcome) }),
        WM_DESTROY => {
            if let Some(d) = DIALOG.with(|d| d.borrow_mut().take()) {
                for f in d.fonts {
                    let _ = unsafe { DeleteObject(HGDIOBJ(f.0)) };
                }
            }
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Opens the settings from inside a window procedure, as the cat's menu does.
    extern "system" fn opener(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_APP {
            open(HWND::default(), Settings::default()).unwrap();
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
            open(HWND::default(), Settings::default()).unwrap();
            command(window().unwrap(), CANCEL);
            for _ in 0..3 {
                PostMessageW(hwnd, WM_APP, WPARAM(0), LPARAM(0)).unwrap();
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
                command(window().unwrap(), CANCEL);
            }
        }
    }

    fn type_in(hwnd: HWND, id: i32, text: &str) {
        unsafe { SetWindowTextW(item(hwnd, id), &HSTRING::from(text)) }.unwrap();
    }

    /// Opens the real window and reads back what an employee would save.
    #[test]
    fn typed_settings_replace_only_what_was_touched() {
        let old = Settings {
            point: "Ленина 5".into(),
            personal: false,
            browser: "edge".into(),
            mail: Some(mail::Account { address: "shop@mail.ru".into(), password: "old".into(), since: 5 }),
            community: Some(community::Account { token: "key".into(), owner: 7, since: 6 }),
            owner_page: "vk.com/owner".into(),
            ..Default::default()
        };
        let hwnd = open(HWND::default(), old.clone()).unwrap();
        assert_eq!(draft(hwnd, &old).unwrap(), old, "nothing touched, nothing changed");

        type_in(hwnd, MAIL_PASSWORD, "new");
        let mail = draft(hwnd, &old).unwrap().mail.unwrap();
        assert_eq!((mail.password.as_str(), mail.since), ("new", 5), "the same mailbox keeps its date");

        type_in(hwnd, MAIL_PASSWORD, "");
        type_in(hwnd, MAIL, "other@mail.ru");
        assert!(draft(hwnd, &old).is_err(), "another mailbox needs its own password");
        type_in(hwnd, MAIL, "");
        type_in(hwnd, VK_KEY, "-");
        let s = draft(hwnd, &old).unwrap();
        assert!(s.mail.is_none() && s.community.is_none() && s.owner_page.is_empty(), "both can be disconnected");

        type_in(hwnd, VK_KEY, "");
        assert!(draft(hwnd, &Settings { community: None, ..old }).is_err(), "alerts need the community key");
        command(hwnd, CANCEL);
        assert!(window().is_none());
    }
}
