//! Notifications of Windows from the messengers: with the cat they only repeat what he shows, so
//! they can be turned off, and on again. Also undoes what version 1.0 did to the browsers.
use crate::registry::*;
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

/// One key per program, with "Enabled" inside.
const APPS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings";
/// What we have changed, so that undo touches nothing else.
const OURS: &str = "Software\\Kuramych";
const QUIET: &str = "Software\\Kuramych\\Quiet";
const SWITCH: &str = "Quiet";
/// Lower case parts of names of browsers and messengers. The long number is Firefox.
const MARKS: [&str; 8] = ["chrome", "edge", "yandex", "яндекс", "opera", "firefox", "308046b0af4a39cb", "telegram"];

fn is_messenger(app: &str) -> bool {
    let app = app.to_lowercase();
    // "MAX" only as a whole word: there is also 3ds Max with something glued to it.
    MARKS.iter().any(|m| app.contains(m)) || app.split(|c: char| !c.is_alphanumeric()).any(|w| w == "max")
}

pub fn are_off() -> bool {
    get_number(HKEY_CURRENT_USER, OURS, SWITCH) == Some(1)
}

/// Turns the notifications off or on again, in Windows itself. Works without administrator rights.
pub fn turn(off: bool) -> bool {
    set_number(HKEY_CURRENT_USER, OURS, SWITCH, off as u32) && turn_in(HKEY_CURRENT_USER, APPS, QUIET, off)
}

/// A program gets its key with its first notification, so new ones are looked for at every start.
pub fn keep_off() {
    if are_off() {
        turn(true);
    }
}

fn turn_in(root: HKEY, apps: &str, ours: &str, off: bool) -> bool {
    let mut ok = true;
    for app in subkeys(root, apps).into_iter().filter(|a| is_messenger(a)) {
        let path = format!("{apps}\\{app}");
        if off && get_number(root, &path, "Enabled") != Some(0) {
            ok &= set_number(root, ours, &app, 1) && set_number(root, &path, "Enabled", 0);
        } else if !off && get_number(root, ours, &app) == Some(1) {
            ok &= set_number(root, &path, "Enabled", 1) && delete(root, ours, &app);
        }
    }
    ok
}

/// Version 1.0 allowed notifications in a browser only from VK or MAX, through its policies.
const POLICIES: [(&str, &str); 3] = [
    ("chrome", "SOFTWARE\\Policies\\Google\\Chrome"),
    ("yandex", "SOFTWARE\\Policies\\YandexBrowser"),
    ("edge", "SOFTWARE\\Policies\\Microsoft\\Edge"),
];
const LIST: &str = "NotificationsAllowedForUrls";
const DEFAULT: &str = "DefaultNotificationsSetting";
const SITES: [&str; 5] = ["https://vk.com", "https://vk.ru", "https://web.vk.me", "https://web.max.ru", "https://max.ru"];

fn listed(root: HKEY, policy: &str) -> Vec<(u32, String)> {
    let path = format!("{policy}\\{LIST}");
    (1..=200).filter_map(|i| Some((i, get_text(root, &path, &i.to_string())?))).collect()
}

/// Some browser still has the limits of version 1.0.
pub fn browser_limited() -> bool {
    POLICIES.iter().any(|(_, p)| listed(HKEY_LOCAL_MACHINE, p).iter().any(|(_, s)| SITES.contains(&s.as_str())))
}

/// Needs administrator rights.
pub fn free_browsers() -> bool {
    POLICIES.iter().fold(true, |ok, (id, p)| restore(HKEY_LOCAL_MACHINE, p, id) && ok)
}

/// Removes our sites from the list and the ban on others, if the ban was ours.
fn restore(root: HKEY, policy: &str, id: &str) -> bool {
    let path = format!("{policy}\\{LIST}");
    let mut ok = true;
    for (i, site) in listed(root, policy) {
        if SITES.contains(&site.as_str()) {
            ok &= delete(root, &path, &i.to_string());
        }
    }
    if get_number(root, OURS, id) == Some(1) {
        ok &= delete(root, policy, DEFAULT) && delete(root, OURS, id);
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{core::HSTRING, Win32::System::Registry::RegDeleteTreeW};

    #[test]
    fn messengers_are_known_by_their_names() {
        for app in ["Chrome", "Google Chrome", "MSEdge", "YandexBrowser.ABC", "Telegram.TelegramDesktop", "ru.oneme.max", "MAX"] {
            assert!(is_messenger(app), "{app}");
        }
        for app in ["Maxthon", "Windows.SystemToast.Print.Notification", "Discord", "Climax"] {
            assert!(!is_messenger(app), "{app}");
        }
    }

    /// Works under a throwaway key of the current user.
    #[test]
    fn notifications_come_back_as_they_were() {
        let user = HKEY_CURRENT_USER;
        let base = format!("Software\\KuramychQuiet{}", std::process::id());
        let (apps, ours) = (format!("{base}\\Apps"), format!("{base}\\Ours"));
        let state = |app: &str| get_number(user, &format!("{apps}\\{app}"), "Enabled");
        for (app, on) in [("Chrome", 1), ("Telegram", 0), ("Printer", 1)] {
            set_number(user, &format!("{apps}\\{app}"), "Enabled", on);
        }
        set_number(user, &format!("{apps}\\MSEdge"), "Other", 1);

        assert!(turn_in(user, &apps, &ours, true) && turn_in(user, &apps, &ours, true));
        assert_eq!([state("Chrome"), state("MSEdge"), state("Telegram"), state("Printer")], [Some(0), Some(0), Some(0), Some(1)]);
        assert!(turn_in(user, &apps, &ours, false));
        assert_eq!([state("Chrome"), state("MSEdge"), state("Telegram")], [Some(1), Some(1), Some(0)], "Telegram was off before us");
        let _ = unsafe { RegDeleteTreeW(user, &HSTRING::from(base)) };
    }

    #[test]
    fn restore_removes_only_our_changes() {
        let user = HKEY_CURRENT_USER;
        let base = format!("Software\\KuramychTest{}", std::process::id());
        let (policy, list) = (format!("{base}\\Policy"), format!("{base}\\Policy\\{LIST}"));
        let id = format!("test{}", std::process::id());
        for (i, site) in ["https://bank.example", SITES[0], SITES[4]].iter().enumerate() {
            set_text(user, &list, &(i + 1).to_string(), site);
        }
        set_number(user, &policy, DEFAULT, 2);
        assert!(restore(user, &policy, &id));
        assert_eq!(listed(user, &policy), [(1, "https://bank.example".to_string())]);
        assert_eq!(get_number(user, &policy, DEFAULT), Some(2), "a ban set by someone else stays");

        set_number(user, OURS, &id, 1);
        assert!(restore(user, &policy, &id));
        assert_eq!(get_number(user, &policy, DEFAULT), None);
        let _ = unsafe { RegDeleteTreeW(user, &HSTRING::from(base)) };
    }
}
