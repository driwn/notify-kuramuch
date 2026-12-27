//! The browsers of this PC, and in which of them a card opens.
use crate::{inbox::Source, registry::*};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::HWND,
        System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    },
};

/// Every browser registers itself here to be offered as the default one.
const LIST: &str = "SOFTWARE\\Clients\\StartMenuInternet";

#[derive(Clone, PartialEq, Debug)]
pub struct Browser {
    /// Its key in the registry, saved in the settings.
    pub id: String,
    pub name: String,
    exe: String,
}

pub fn all() -> Vec<Browser> {
    let mut found = listed(HKEY_CURRENT_USER, LIST);
    found.extend(listed(HKEY_LOCAL_MACHINE, LIST));
    let mut all: Vec<Browser> = Vec::new();
    for b in found {
        if std::path::Path::new(&b.exe).is_file() && !all.iter().any(|a| a.id == b.id || a.exe.eq_ignore_ascii_case(&b.exe)) {
            all.push(b);
        }
    }
    all
}

fn listed(root: HKEY, list: &str) -> Vec<Browser> {
    let browser = |id: String| {
        let path = format!("{list}\\{id}");
        let exe = program(&get_text(root, &format!("{path}\\shell\\open\\command"), "")?)?;
        let name = get_text(root, &path, "").filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone());
        let name = if id.to_lowercase().contains("yandex") { "Яндекс Браузер".into() } else { name };
        Some(Browser { id, name, exe })
    };
    // Internet Explorer is still on the list, but VK does not open in it.
    subkeys(root, list).into_iter().filter(|id| !id.eq_ignore_ascii_case("IEXPLORE.EXE")).filter_map(browser).collect()
}

/// The program in a command line.
fn program(command: &str) -> Option<String> {
    let command = command.trim();
    let exe = match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => &command[..command.to_ascii_lowercase().find(".exe")? + 4],
    };
    (!exe.is_empty()).then(|| exe.into())
}

/// The chosen browser. None when nothing is chosen or it has been removed from the PC.
pub fn find(id: &str) -> Option<Browser> {
    if id.is_empty() {
        return None;
    }
    all().into_iter().find(|b| b.id == id)
}

/// The page of a personal chat for an ordinary browser; the cat's own window has its own addresses.
pub fn chat_page(source: Source, chat: u64) -> String {
    match (source, chat) {
        (Source::Max, 0) => "https://web.max.ru".into(),
        (Source::Max, id) => format!("https://web.max.ru/{id}"),
        (_, 0) => "https://vk.com/im".into(),
        (_, id) => format!("https://vk.com/im?sel={id}"),
    }
}

/// Opens an address, in the browser of Windows when there is no chosen one or it does not start.
pub fn open(hwnd: HWND, url: &str, browser: Option<&Browser>) {
    let run = |file: &str, with: &str| unsafe {
        ShellExecuteW(hwnd, w!("open"), &HSTRING::from(file), &HSTRING::from(with), PCWSTR::null(), SW_SHOWNORMAL).0 as usize > 32
    };
    // Telegram opens as a program, and that is not a page.
    let page = url.starts_with("https://") && !url.contains('"');
    if !browser.filter(|_| page).is_some_and(|b| run(&b.exe, &format!("\"{url}\""))) {
        run(url, "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::RegDeleteTreeW;

    #[test]
    fn the_program_is_taken_from_a_command() {
        for (command, exe) in [
            ("\"C:\\Program Files\\A b\\chrome.exe\"", Some("C:\\Program Files\\A b\\chrome.exe")),
            ("\"C:\\y\\browser.exe\" --x \"1\"", Some("C:\\y\\browser.exe")),
            ("C:\\Program Files\\Opera\\Launcher.EXE -a", Some("C:\\Program Files\\Opera\\Launcher.EXE")),
            ("\"\"", None),
            ("what", None),
        ] {
            assert_eq!(program(command).as_deref(), exe, "{command}");
        }
    }

    #[test]
    fn browsers_are_read_from_the_registry() {
        let user = HKEY_CURRENT_USER;
        let list = format!("Software\\KuramychBrowsers{}", std::process::id());
        for (id, name) in [("Google Chrome", "Google Chrome"), ("YandexBrowser.X1", "Yandex"), ("IEXPLORE.EXE", "Internet Explorer")] {
            set_text(user, &format!("{list}\\{id}"), "", name);
            set_text(user, &format!("{list}\\{id}\\shell\\open\\command"), "", "\"C:\\b.exe\"");
        }
        set_text(user, &format!("{list}\\Broken"), "", "No command");
        let names: Vec<_> = listed(user, &list).into_iter().map(|b| b.name).collect();
        let _ = unsafe { RegDeleteTreeW(user, &HSTRING::from(list)) };
        assert_eq!(names, ["Google Chrome", "Яндекс Браузер"]);
    }

    #[test]
    fn a_removed_browser_is_not_found() {
        assert_eq!((find(""), find("No such browser")), (None, None));
    }

    #[test]
    fn chats_have_pages_in_a_browser() {
        assert_eq!(chat_page(Source::Personal, 7), "https://vk.com/im?sel=7");
        assert_eq!(chat_page(Source::Personal, 0), "https://vk.com/im");
        assert_eq!(chat_page(Source::Max, 7), "https://web.max.ru/7");
        assert_eq!(chat_page(Source::Max, 0), "https://web.max.ru");
    }
}
