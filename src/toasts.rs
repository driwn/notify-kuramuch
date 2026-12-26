//! Reads the notifications that programs show through Windows. This is how personal messages are
//! seen where the messenger gives them to nobody else: VK in the browser, Telegram, MAX.
use crate::{
    inbox::{Card, Key, Source},
    settings::log,
    text::instant_of,
    worker::{wait, Dismiss, Event},
};
use std::{
    collections::HashSet,
    mem::size_of,
    sync::{mpsc::Receiver, Mutex},
    time::Duration,
};
use windows::{
    core::{h, Result, PWSTR},
    Win32::{
        Foundation::CloseHandle,
        System::{Diagnostics::ToolHelp::*, Threading::*, WinRT::*},
    },
    UI::Notifications::{Management::*, *},
};

const POLL: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_secs(5);

/// Whose notifications are read.
#[derive(Clone, Copy)]
pub struct Origin {
    pub source: Source,
    /// For the employee: "Chrome закрыт".
    pub name: &'static str,
    pub process: &'static str,
    /// Lower case parts of the name under which Windows shows its notifications.
    pub marks: &'static [&'static str],
    /// What a click on the card opens; without it, the program itself.
    pub page: Option<&'static str>,
}

pub static TELEGRAM: Origin = Origin { source: Source::Telegram, name: "Telegram", process: "Telegram.exe", marks: &["telegram"], page: None };
pub static MAX: Origin = Origin { source: Source::Max, name: "MAX", process: "max.exe", marks: &["max"], page: None };

impl Origin {
    /// Short marks must be a whole word: "MAX", but not "3dsmaxed".
    pub fn owns(&self, app: &str) -> bool {
        let app = app.to_lowercase();
        self.marks.iter().any(|m| if m.len() > 3 { app.contains(m) } else { app.split(|c: char| !c.is_alphanumeric()).any(|w| w == *m) })
    }
}

/// Runs until the window lets it go. Toasts of closed cards are removed from Windows too,
/// so that they do not come back after a restart.
pub fn watch(origin: Origin, orders: Receiver<Dismiss>, emit: impl Fn(Event)) {
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let mut seen = HashSet::new();
    loop {
        let problem = match session(&origin, &orders, &emit, &mut seen) {
            Ok(true) => return,
            Ok(false) => "Windows не разрешает мне читать уведомления".into(),
            Err(e) => format!("Не вижу уведомления Windows, ошибка {:08X}", e.code().0),
        };
        emit(Event::Problem(Some(problem)));
        if wait(&orders, RETRY, |_| {}) {
            return;
        }
    }
}

/// True when the window no longer needs this thread, false when Windows refuses access.
fn session(origin: &Origin, orders: &Receiver<Dismiss>, emit: &impl Fn(Event), seen: &mut HashSet<u32>) -> Result<bool> {
    let listener = UserNotificationListener::Current()?;
    if listener.RequestAccessAsync()?.get()? != UserNotificationListenerAccessStatus::Allowed {
        return Ok(false);
    }
    let mut open = None;
    for round in 0u32.. {
        let list = listener.GetNotificationsAsync(NotificationKinds::Toast)?.get()?;
        if round == 0 {
            log(&format!("{:?}: {} notifications in Windows", origin.source, list.Size()?));
        }
        let mut present = HashSet::new();
        for i in 0..list.Size()? {
            let Ok(n) = list.GetAt(i) else { continue };
            let Ok(id) = n.Id() else { continue };
            present.insert(id);
            if seen.contains(&id) {
                continue;
            }
            let app = app_name(&n);
            introduce(&app);
            if origin.owns(&app) {
                match read(origin, &n, id) {
                    Ok(card) => emit(Event::Card(card)),
                    Err(e) => log(&format!("a notification from {app} could not be read: {:08X}", e.code().0)),
                }
            }
        }
        *seen = present;
        if round % 5 == 0 {
            let now = running(origin.process).is_some();
            if open != Some(now) {
                open = Some(now);
                emit(Event::Problem((!now).then(|| format!("{} закрыт, сообщения {} не вижу", origin.name, origin.source.label()))));
            }
        }
        let stop = wait(orders, POLL, |Dismiss(key)| {
            let _ = listener.RemoveNotification(key.id as u32);
        });
        if stop {
            break;
        }
    }
    Ok(true)
}

/// Every program is named in the log once: if a messenger comes under an unexpected name, the
/// report shows it.
fn introduce(app: &str) {
    static MET: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let Ok(mut met) = MET.lock() else { return };
    if met.len() < 50 && !met.iter().any(|m| m == app) {
        met.push(app.to_owned());
        log(&format!("notifications come from: {app}"));
    }
}

fn app_name(n: &UserNotification) -> String {
    n.AppInfo().and_then(|a| a.DisplayInfo()).and_then(|d| d.DisplayName()).map(|s| s.to_string()).unwrap_or_default()
}

fn read(origin: &Origin, n: &UserNotification, id: u32) -> Result<Card> {
    let list = n.Notification()?.Visual()?.GetBinding(h!("ToastGeneric"))?.GetTextElements()?;
    let text = |i| list.GetAt(i).and_then(|t| t.Text()).map(|s| s.to_string()).unwrap_or_default();
    Ok(Card {
        key: Key { source: origin.source, id: id as u64 },
        version: 0,
        title: text(0),
        body: body(origin.source, text(1), text(2)),
        at: instant_of(n.CreationTime().map_or(i64::MAX, |t| to_unix(t.UniversalTime))),
        url: origin.page.map(Into::into).or_else(|| running(origin.process).and_then(program)).unwrap_or_default(),
        by_hand: true,
    })
}

/// In a group chat Telegram puts the author on the second line and the message on the third.
fn body(source: Source, second: String, third: String) -> String {
    if source == Source::Telegram && !third.is_empty() {
        format!("{second}: {third}")
    } else {
        second
    }
}

/// WinRT time counts 100 ns steps from 1601.
fn to_unix(universal: i64) -> i64 {
    universal / 10_000_000 - 11_644_473_600
}

/// Id of a running program. When Windows does not tell, 0: better than a false alarm.
fn running(exe: &str) -> Option<u32> {
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return Some(0) };
        let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut p).is_ok();
        let mut found = None;
        while more && found.is_none() {
            let len = p.szExeFile.iter().position(|c| *c == 0).unwrap_or(p.szExeFile.len());
            found = String::from_utf16_lossy(&p.szExeFile[..len]).eq_ignore_ascii_case(exe).then_some(p.th32ProcessID);
            more = Process32NextW(snap, &mut p).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}

/// Path of a running program. Started once more, a messenger brings its window to the front.
fn program(id: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let (mut buf, mut len) = ([0u16; 1024], 1024);
        let done = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        done.ok().map(|_| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_time_becomes_unix_time() {
        assert_eq!(to_unix(116_444_736_000_000_000), 0);
        assert_eq!(to_unix(116_444_736_000_000_000 + 90 * 10_000_000), 90);
    }

    #[test]
    fn notifications_are_matched_by_program() {
        assert!(TELEGRAM.owns("Telegram") && TELEGRAM.owns("Telegram Desktop") && TELEGRAM.owns("Telegram.TelegramDesktop"));
        assert!(MAX.owns("MAX") && MAX.owns("Max") && MAX.owns("ru.oneme.max"));
        assert!(!MAX.owns("Maxthon") && !MAX.owns("Climax") && !MAX.owns("Telegram"));
    }

    #[test]
    fn author_in_a_group_is_shown() {
        assert_eq!(body(Source::Telegram, "Анна".into(), "Привет".into()), "Анна: Привет");
        assert_eq!(body(Source::Telegram, "Привет".into(), String::new()), "Привет");
        assert_eq!(body(Source::Personal, "Привет".into(), "vk.com".into()), "Привет");
    }

    #[test]
    fn a_running_program_has_a_path() {
        let me = std::env::current_exe().unwrap();
        let path = running(me.file_name().unwrap().to_str().unwrap()).and_then(program).unwrap();
        assert!(path.to_lowercase().ends_with(".exe") && std::path::Path::new(&path).exists(), "{path}");
        assert_eq!(running("no-such-program.exe"), None);
    }

    #[test]
    #[ignore = "slow, run with: cargo test --release leak -- --ignored --nocapture --test-threads=1"]
    fn leak_poll() {
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let listener = UserNotificationListener::Current().unwrap();
        crate::leak::check("notification list", 200, crate::leak::NO_CACHE, || {
            listener.GetNotificationsAsync(NotificationKinds::Toast).unwrap().get().unwrap();
        });
        crate::leak::check("process list", 70, crate::leak::NO_CACHE, || {
            running("chrome.exe");
        });
    }

    #[test]
    fn finds_processes_by_name() {
        assert!(running("SVCHOST.exe").is_some());
    }
}
