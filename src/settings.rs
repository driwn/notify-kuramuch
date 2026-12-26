//! Everything kept between runs lives in %APPDATA%\Kotik. Passwords and keys are encrypted.
use crate::{community, mail, registry, secrets, text::unix_now};
use std::{fs, io::Write, path::PathBuf};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_NAME: &str = "Kotik";
const LOG_LIMIT: u64 = 256 * 1024;

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    /// Bottom right corner of the window in screen pixels.
    pub corner: Option<(i32, i32)>,
    pub sound: bool,
    /// Smooth motion; without it the cat changes once a second.
    pub smooth: bool,
    /// Name of the copy center, used in alerts to the owner.
    pub point: String,
    /// Watch personal VK messages through this browser.
    pub personal: bool,
    pub browser: String,
    /// A personal message has come through this browser at least once.
    pub proven: bool,
    pub mail: Option<mail::Account>,
    pub community: Option<community::Account>,
    /// The owner's VK page as it was typed.
    pub owner_page: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            corner: None,
            sound: true,
            smooth: true,
            point: String::new(),
            personal: true,
            browser: "chrome".into(),
            proven: false,
            mail: None,
            community: None,
            owner_page: String::new(),
        }
    }
}

fn folder() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join("Kotik");
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn parse(text: &str) -> Settings {
    let get = |key: &str| text.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim());
    let number = |key: &str| get(key).and_then(|v| v.parse::<i64>().ok());
    let line = |key: &str| get(key).unwrap_or("").to_owned();
    let secret = |key: &str| get(key).and_then(secrets::unprotect).filter(|s| !s.is_empty());
    let since = |key: &str| number(key).unwrap_or_else(unix_now);
    Settings {
        corner: get("corner").and_then(|v| v.split_once(',')).and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?))),
        sound: get("sound") != Some("0"),
        smooth: get("smooth") != Some("0"),
        point: line("point"),
        personal: get("personal") != Some("0"),
        browser: get("browser").unwrap_or("chrome").to_owned(),
        proven: get("proven") == Some("1"),
        mail: get("mail")
            .filter(|a| !a.is_empty())
            .and_then(|a| Some(mail::Account { address: a.to_owned(), password: secret("mail_password")?, since: since("mail_since") })),
        community: secret("vk_key").map(|token| community::Account {
            token,
            group: number("vk_group").unwrap_or(0),
            name: line("vk_name"),
            owner: number("vk_owner").unwrap_or(0),
            since: since("vk_since"),
        }),
        owner_page: line("owner_page"),
    }
}

fn print(s: &Settings) -> Option<String> {
    let line = |v: &str| v.replace(['\r', '\n'], " ");
    let mut out = format!(
        "sound={}\nsmooth={}\npoint={}\npersonal={}\nbrowser={}\nproven={}\nowner_page={}\n",
        s.sound as u8,
        s.smooth as u8,
        line(&s.point),
        s.personal as u8,
        s.browser,
        s.proven as u8,
        line(&s.owner_page)
    );
    if let Some((x, y)) = s.corner {
        out += &format!("corner={x},{y}\n");
    }
    if let Some(m) = &s.mail {
        out += &format!("mail={}\nmail_password={}\nmail_since={}\n", line(&m.address), secrets::protect(&m.password)?, m.since);
    }
    if let Some(c) = &s.community {
        out += &format!(
            "vk_key={}\nvk_group={}\nvk_name={}\nvk_owner={}\nvk_since={}\n",
            secrets::protect(&c.token)?,
            c.group,
            line(&c.name),
            c.owner,
            c.since
        );
    }
    Some(out)
}

fn read(name: &str) -> Option<String> {
    fs::read_to_string(folder()?.join(name)).ok()
}

/// Writes next to the file and swaps, so that a power cut does not leave half a file.
fn write(name: &str, text: &str) {
    let Some(dir) = folder() else { return };
    let fresh = dir.join(format!("{name}.new"));
    if let Err(e) = fs::write(&fresh, text).and_then(|_| fs::rename(&fresh, dir.join(name))) {
        log(&format!("{name} not saved: {e}"));
    }
}

/// Puts a page next to the settings, to open it in the browser.
pub fn write_page(name: &str, page: &[u8]) -> Option<PathBuf> {
    let path = folder()?.join(name);
    match fs::write(&path, page) {
        Ok(()) => Some(path),
        Err(e) => {
            log(&format!("{name} not saved: {e}"));
            None
        }
    }
}

/// None on the very first run.
pub fn load() -> Option<Settings> {
    read("settings.txt").map(|t| parse(&t))
}

pub fn save(s: &Settings) {
    match print(s) {
        Some(text) => write("settings.txt", &text),
        None => log("settings not saved: Windows refused to encrypt"),
    }
}

pub fn load_dismissed() -> String {
    read("dismissed.txt").unwrap_or_default()
}

pub fn save_dismissed(text: &str) {
    write("dismissed.txt", text);
}

/// Problems only. Names and texts of customers are never written here.
pub fn log(line: &str) {
    let Some(path) = folder().map(|d| d.join("kotik.log")) else { return };
    if fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT) {
        let _ = fs::remove_file(&path);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{} {line}", unix_now());
    }
}

pub fn autostart() -> bool {
    registry::get_text(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME).is_some()
}

pub fn set_autostart(on: bool) {
    let done = match std::env::current_exe() {
        Ok(exe) if on => registry::set_text(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME, &format!("\"{}\"", exe.display())),
        _ => registry::delete(HKEY_CURRENT_USER, RUN_KEY, RUN_NAME),
    };
    if !done {
        log(&format!("autostart {on} failed"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_round_trip() {
        let full = Settings {
            corner: Some((-300, 1040)),
            sound: false,
            smooth: false,
            point: "Ленина 5 = центр".into(),
            personal: false,
            browser: "yandex".into(),
            proven: true,
            mail: Some(mail::Account { address: "shop@mail.ru".into(), password: "p=a\"s s".into(), since: 5 }),
            community: Some(community::Account { token: "vk1.a.key".into(), group: 42, name: "Копицентр".into(), owner: 12, since: 6 }),
            owner_page: "https://vk.com/owner".into(),
        };
        let text = print(&full).unwrap();
        assert!(!text.contains("vk1.a.key") && !text.contains("p=a"), "secrets are encrypted");
        for s in [full, Settings::default()] {
            assert_eq!(parse(&print(&s).unwrap()), s);
        }
    }

    #[test]
    fn broken_settings_fall_back_to_defaults() {
        assert_eq!(parse("corner=abc\nwhat\n=\nsound\nmail=a@b.ru\nmail_password=zz\nvk_key="), Settings::default());
    }
}
