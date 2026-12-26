//! Browsers that show messages of VK and MAX, and their notification settings.
use crate::{inbox::Source, registry::*, toasts::Origin};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::HWND,
        System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
};

/// A messenger opened in a browser.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Site {
    Vk,
    Max,
}

impl Site {
    /// Word for the command line.
    pub fn id(self) -> &'static str {
        if self == Site::Vk {
            "vk"
        } else {
            "max"
        }
    }

    pub fn chats(self) -> &'static str {
        if self == Site::Vk {
            "https://vk.com/im"
        } else {
            "https://web.max.ru"
        }
    }

    fn addresses(self) -> &'static [&'static str] {
        if self == Site::Vk {
            &["https://vk.com", "https://vk.ru", "https://web.vk.me"]
        } else {
            &["https://web.max.ru", "https://max.ru"]
        }
    }
}

const LIST: &str = "NotificationsAllowedForUrls";
const DEFAULT: &str = "DefaultNotificationsSetting";
const BLOCK: u32 = 2;
/// Remembers that the default was set by us, so that undo removes only our own change.
const OURS: &str = "SOFTWARE\\Kuramych";
const TOASTS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\PushNotifications";
const TOAST_APPS: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings";

#[derive(PartialEq, Debug)]
pub struct Browser {
    pub id: &'static str,
    pub name: &'static str,
    pub process: &'static str,
    /// Lower case parts of the name under which Windows shows its notifications.
    marks: &'static [&'static str],
    policy: Option<&'static str>,
}

pub static ALL: [Browser; 5] = [
    Browser { id: "chrome", name: "Chrome", process: "chrome.exe", marks: &["chrome"], policy: Some("SOFTWARE\\Policies\\Google\\Chrome") },
    Browser {
        id: "yandex",
        name: "Яндекс Браузер",
        process: "browser.exe",
        marks: &["yandex", "яндекс"],
        policy: Some("SOFTWARE\\Policies\\YandexBrowser"),
    },
    Browser { id: "edge", name: "Edge", process: "msedge.exe", marks: &["edge"], policy: Some("SOFTWARE\\Policies\\Microsoft\\Edge") },
    Browser { id: "opera", name: "Opera", process: "opera.exe", marks: &["opera"], policy: None },
    Browser { id: "firefox", name: "Firefox", process: "firefox.exe", marks: &["firefox"], policy: None },
];

/// Places in `ALL` of the browsers found on this computer, all of them when none is found.
pub fn installed() -> Vec<usize> {
    const CLIENTS: &str = "SOFTWARE\\Clients\\StartMenuInternet";
    let names: Vec<String> = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().flat_map(|root| subkeys(root, CLIENTS)).collect();
    let found: Vec<usize> = (0..ALL.len()).filter(|i| names.iter().any(|n| ALL[*i].owns(n))).collect();
    if found.is_empty() {
        (0..ALL.len()).collect()
    } else {
        found
    }
}

/// The browser that opens links on this computer.
pub fn default() -> &'static Browser {
    const CHOICE: &str = "Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https\\UserChoice";
    let id = get_text(HKEY_CURRENT_USER, CHOICE, "ProgId").unwrap_or_default();
    ALL.iter().find(|b| b.owns(&id)).unwrap_or(&ALL[0])
}

pub fn by_id(id: &str) -> &'static Browser {
    ALL.iter().find(|b| b.id == id).unwrap_or(&ALL[0])
}

impl Browser {
    pub fn owns(&self, app: &str) -> bool {
        let app = app.to_lowercase();
        self.marks.iter().any(|m| app.contains(m))
    }

    /// Notifications of this browser as messages of a site.
    pub fn origin(&self, site: Site) -> Origin {
        let source = if site == Site::Vk { Source::Personal } else { Source::Max };
        Origin { source, name: self.name, process: self.process, marks: self.marks, page: Some(site.chats()) }
    }

    pub fn can_be_set_up(&self) -> bool {
        self.policy.is_some()
    }

    /// The site is already on the list of allowed ones.
    pub fn is_set_up(&self, site: Site) -> bool {
        self.policy.is_some_and(|p| listed(HKEY_LOCAL_MACHINE, p).iter().any(|(_, s)| s == site.addresses()[0]))
    }

    /// Opens a page in this browser, whatever the default one is.
    pub fn open(&self, url: &str) {
        let run = |file: &str, arguments: &str| unsafe {
            let (file, arguments) = (HSTRING::from(file), HSTRING::from(arguments));
            ShellExecuteW(HWND::default(), w!("open"), &file, &arguments, PCWSTR::null(), SW_SHOWNORMAL).0 as usize > 32
        };
        if !run(self.process, url) {
            run(url, "");
        }
    }

    /// Allows notifications from this site only. Needs administrator rights.
    pub fn allow_only(&self, site: Site) -> bool {
        self.policy.is_some_and(|p| allow(HKEY_LOCAL_MACHINE, p, self.id, site))
    }

    /// Removes our sites from the list and the ban on others, if the ban was ours.
    pub fn restore(&self) -> bool {
        self.policy.is_some_and(|p| restore(HKEY_LOCAL_MACHINE, p, self.id))
    }
}

/// Turns notifications of this program on in Windows itself. No administrator rights needed.
pub fn enable_in_windows(origin: &Origin) {
    let user = HKEY_CURRENT_USER;
    if get_number(user, TOASTS, "ToastEnabled") == Some(0) {
        set_number(user, TOASTS, "ToastEnabled", 1);
    }
    for app in subkeys(user, TOAST_APPS).into_iter().filter(|a| origin.owns(a)) {
        let path = format!("{TOAST_APPS}\\{app}");
        if get_number(user, &path, "Enabled") == Some(0) {
            set_number(user, &path, "Enabled", 1);
        }
    }
}

fn listed(root: HKEY, policy: &str) -> Vec<(u32, String)> {
    let path = format!("{policy}\\{LIST}");
    (1..=200).filter_map(|i| Some((i, get_text(root, &path, &i.to_string())?))).collect()
}

fn allow(root: HKEY, policy: &str, id: &str, site: Site) -> bool {
    let path = format!("{policy}\\{LIST}");
    let mut ok = true;
    for site in site.addresses() {
        let now = listed(root, policy);
        if now.iter().all(|(_, v)| v != site) {
            let free = (1..).find(|i| now.iter().all(|(n, _)| n != i)).unwrap_or(1);
            ok &= set_text(root, &path, &free.to_string(), site);
        }
    }
    if get_number(root, policy, DEFAULT).is_none() {
        ok &= set_number(root, OURS, id, 1) && set_number(root, policy, DEFAULT, BLOCK);
    }
    ok
}

fn restore(root: HKEY, policy: &str, id: &str) -> bool {
    let path = format!("{policy}\\{LIST}");
    let mut ok = true;
    for (i, site) in listed(root, policy) {
        if [Site::Vk, Site::Max].iter().any(|s| s.addresses().contains(&site.as_str())) {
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
    use windows::Win32::System::Registry::RegDeleteTreeW;

    #[test]
    fn notifications_are_matched_by_browser() {
        assert!(by_id("chrome").owns("Google Chrome"));
        assert!(by_id("yandex").owns("Яндекс Браузер"));
        assert!(by_id("edge").owns("Microsoft Edge"));
        assert!(!by_id("chrome").owns("Discord"));
        assert_eq!(by_id("unknown").id, "chrome");
    }

    /// Works under a throwaway key of the current user, the real policies are not touched.
    #[test]
    fn restore_removes_only_our_changes() {
        let user = HKEY_CURRENT_USER;
        let base = format!("Software\\KuramychTest{}", std::process::id());
        let (policy, list) = (format!("{base}\\Policy"), format!("{base}\\Policy\\{LIST}"));
        let id = format!("test{}", std::process::id());
        set_text(user, &list, "1", "https://bank.example");

        assert!(allow(user, &policy, &id, Site::Vk));
        assert!(allow(user, &policy, &id, Site::Vk), "the second time changes nothing");
        assert_eq!(listed(user, &policy).len(), 1 + Site::Vk.addresses().len());
        assert!(allow(user, &policy, &id, Site::Max));
        assert_eq!(get_number(user, &policy, DEFAULT), Some(BLOCK));

        assert!(restore(user, &policy, &id));
        assert_eq!(listed(user, &policy), [(1, "https://bank.example".to_string())]);
        assert_eq!(get_number(user, &policy, DEFAULT), None);

        set_number(user, &policy, DEFAULT, 1);
        assert!(allow(user, &policy, &id, Site::Max) && restore(user, &policy, &id));
        assert_eq!(get_number(user, &policy, DEFAULT), Some(1), "a default set by someone else stays");

        let _ = unsafe { RegDeleteTreeW(user, &HSTRING::from(base)) };
    }
}
