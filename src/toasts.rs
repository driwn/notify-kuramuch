//! Reads the notifications that the browser shows through Windows. This is how personal VK messages
//! are seen: the VK API does not give them to new apps.
use crate::{
    browser::Browser,
    inbox::{Card, Key, Source},
    text::instant_of,
    worker::{Event, Order},
};
use std::{collections::HashSet, mem::size_of, sync::mpsc::Receiver, time::Duration};
use windows::{
    core::{h, Result},
    Win32::{
        Foundation::CloseHandle,
        System::{Diagnostics::ToolHelp::*, WinRT::*},
    },
    UI::Notifications::{Management::*, *},
};

const POLL: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_secs(5);

/// Runs until the window lets it go. Toasts of closed cards are removed from Windows too,
/// so that they do not come back after a restart.
pub fn watch(browser: &'static Browser, orders: Receiver<Order>, emit: impl Fn(Event)) {
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let mut seen = HashSet::new();
    loop {
        let problem = match session(browser, &orders, &emit, &mut seen) {
            Ok(true) => return,
            Ok(false) => "Windows не разрешает мне читать уведомления".into(),
            Err(e) => format!("Не вижу уведомления Windows, ошибка {:08X}", e.code().0),
        };
        emit(Event::Problem(Some(problem)));
        if Order::wait(&orders, RETRY, |_| {}) {
            return;
        }
    }
}

/// True when the window no longer needs this thread, false when Windows refuses access.
fn session(browser: &Browser, orders: &Receiver<Order>, emit: &impl Fn(Event), seen: &mut HashSet<u32>) -> Result<bool> {
    let listener = UserNotificationListener::Current()?;
    if listener.RequestAccessAsync()?.get()? != UserNotificationListenerAccessStatus::Allowed {
        return Ok(false);
    }
    let mut open = None;
    for round in 0u32.. {
        let list = listener.GetNotificationsAsync(NotificationKinds::Toast)?.get()?;
        let mut present = HashSet::new();
        for i in 0..list.Size()? {
            let Ok(n) = list.GetAt(i) else { continue };
            let Ok(id) = n.Id() else { continue };
            present.insert(id);
            if !seen.contains(&id) && browser.owns(&app_name(&n)) {
                if let Ok(card) = read(&n, id) {
                    emit(Event::Card(card));
                }
            }
        }
        *seen = present;
        if round % 5 == 0 {
            let now = running(browser.process);
            if open != Some(now) {
                open = Some(now);
                emit(Event::Problem((!now).then(|| format!("{} закрыт, личку VK не вижу", browser.name))));
            }
        }
        let stop = Order::wait(orders, POLL, |order| {
            if let Order::Dismiss(key) = order {
                let _ = listener.RemoveNotification(key.id as u32);
            }
        });
        if stop {
            break;
        }
    }
    Ok(true)
}

fn app_name(n: &UserNotification) -> String {
    n.AppInfo().and_then(|a| a.DisplayInfo()).and_then(|d| d.DisplayName()).map(|s| s.to_string()).unwrap_or_default()
}

fn read(n: &UserNotification, id: u32) -> Result<Card> {
    let list = n.Notification()?.Visual()?.GetBinding(h!("ToastGeneric"))?.GetTextElements()?;
    let text = |i| list.GetAt(i).and_then(|t| t.Text()).map(|s| s.to_string()).unwrap_or_default();
    Ok(Card {
        key: Key { source: Source::Personal, id: id as u64 },
        version: 0,
        title: text(0),
        body: text(1),
        at: instant_of(n.CreationTime().map_or(i64::MAX, |t| to_unix(t.UniversalTime))),
        url: "https://vk.com/im".into(),
        alerted: false,
    })
}

/// WinRT time counts 100 ns steps from 1601.
fn to_unix(universal: i64) -> i64 {
    universal / 10_000_000 - 11_644_473_600
}

fn running(exe: &str) -> bool {
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return true };
        let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut p).is_ok();
        let mut found = false;
        while more && !found {
            let len = p.szExeFile.iter().position(|c| *c == 0).unwrap_or(p.szExeFile.len());
            found = String::from_utf16_lossy(&p.szExeFile[..len]).eq_ignore_ascii_case(exe);
            more = Process32NextW(snap, &mut p).is_ok();
        }
        let _ = CloseHandle(snap);
        found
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
        assert!(running("SVCHOST.exe"));
        assert!(!running("no-such-program.exe"));
    }
}
