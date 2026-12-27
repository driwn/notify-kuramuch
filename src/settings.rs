//! Everything kept between runs lives in %APPDATA%\Kotik. Passwords and keys are encrypted.
use crate::{community, inbox::Source, layout::SIZES, mail, registry, secrets, telegram, text::unix_now};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_NAME: &str = "Kotik";
pub const LOG: &str = "kotik.log";
/// A longer log loses its older half.
const LOG_LIMIT: u64 = 256 * 1024;

/// A messenger watched in the cat's own window.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Watched {
    pub on: bool,
    /// Somebody has signed in there.
    pub proven: bool,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    /// Bottom right corner of the window in screen pixels.
    pub corner: Option<(i32, i32)>,
    pub sound: bool,
    /// Smooth motion; without it the cat changes once a second.
    pub smooth: bool,
    /// How large the cat and the cards are, in percent, one of `layout::SIZES`.
    pub size: u32,
    /// Personal VK messages.
    pub personal: Watched,
    pub mail: Option<mail::Account>,
    pub community: Option<community::Account>,
    /// Personal Telegram.
    pub bot: Option<telegram::Account>,
    pub max: Watched,
    /// The browser in which the cards of a source open. Empty: the cat's own window for personal VK
    /// and MAX, the browser of Windows for the others.
    pub browsers: [String; Source::COUNT],
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            corner: None,
            sound: true,
            smooth: true,
            size: 100,
            personal: Watched::default(),
            mail: None,
            community: None,
            bot: None,
            max: Watched::default(),
            browsers: Default::default(),
        }
    }
}

impl Settings {
    /// The switch of a source that is watched in the cat's own window.
    pub fn watched(&mut self, source: Source) -> Option<&mut Watched> {
        match source {
            Source::Personal => Some(&mut self.personal),
            Source::Max => Some(&mut self.max),
            _ => None,
        }
    }

    /// Nothing is connected yet.
    pub fn is_empty(&self) -> bool {
        !self.personal.on && !self.max.on && self.mail.is_none() && self.community.is_none() && self.bot.is_none()
    }
}

/// Names of the lines in the file, in the order of the sources.
const BROWSERS: [&str; Source::COUNT] = ["personal_browser", "community_browser", "mail_browser", "telegram_browser", "max_opens_in"];

fn folder() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?).join("Kotik");
    fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn parse(text: &str) -> Settings {
    let get = |key: &str| text.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim());
    let number = |key: &str| get(key).and_then(|v| v.parse::<i64>().ok());
    let line = |key: &str| get(key).unwrap_or("").to_owned();
    // What Windows cannot decrypt becomes empty: the server refuses it, and the cat says so. To drop
    // the source would mean to stop watching without a word.
    let secret = |key: &str| get(key).filter(|v| !v.is_empty()).map(|v| secrets::unprotect(v).unwrap_or_default());
    let flag = |key: &str| get(key) == Some("1");
    let since = |key: &str| number(key).unwrap_or_else(unix_now);
    Settings {
        corner: get("corner").and_then(|v| v.split_once(',')).and_then(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?))),
        sound: get("sound") != Some("0"),
        smooth: get("smooth") != Some("0"),
        size: number("size").and_then(|v| SIZES.into_iter().find(|s| *s as i64 == v)).unwrap_or(100),
        personal: Watched { on: flag("personal"), proven: flag("personal_signed") },
        mail: get("mail")
            .filter(|a| !a.is_empty())
            .and_then(|a| Some(mail::Account { address: a.to_owned(), password: secret("mail_password")?, since: since("mail_since") })),
        community: secret("vk_key").map(|token| community::Account {
            token,
            group: number("vk_group").unwrap_or(0),
            name: line("vk_name"),
            since: since("vk_since"),
        }),
        bot: secret("telegram_key").map(|token| telegram::Account { token, bot: line("telegram_bot") }),
        max: Watched { on: flag("max"), proven: flag("max_signed") },
        browsers: BROWSERS.map(line),
    }
}

fn print(s: &Settings) -> Option<String> {
    let line = |v: &str| v.replace(['\r', '\n'], " ");
    let mut out = format!(
        "sound={}\nsmooth={}\nsize={}\npersonal={}\npersonal_signed={}\nmax={}\nmax_signed={}\n",
        s.sound as u8, s.smooth as u8, s.size, s.personal.on as u8, s.personal.proven as u8, s.max.on as u8, s.max.proven as u8
    );
    if let Some((x, y)) = s.corner {
        out += &format!("corner={x},{y}\n");
    }
    for (key, id) in BROWSERS.iter().zip(&s.browsers).filter(|(_, id)| !id.is_empty()) {
        out += &format!("{key}={}\n", line(id));
    }
    if let Some(m) = &s.mail {
        out += &format!("mail={}\nmail_password={}\nmail_since={}\n", line(&m.address), secrets::protect(&m.password)?, m.since);
    }
    if let Some(c) = &s.community {
        out += &format!("vk_key={}\nvk_group={}\nvk_name={}\nvk_since={}\n", secrets::protect(&c.token)?, c.group, line(&c.name), c.since);
    }
    if let Some(b) = &s.bot {
        out += &format!("telegram_key={}\ntelegram_bot={}\n", secrets::protect(&b.token)?, line(&b.bot));
    }
    Some(out)
}

pub fn path(name: &str) -> Option<PathBuf> {
    folder().map(|d| d.join(name))
}

pub fn read(name: &str) -> Option<String> {
    fs::read(path(name)?).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub fn remove(name: &str) {
    let _ = path(name).map(fs::remove_file);
}

/// Writes next to the file and swaps, so that a power cut does not leave half a file.
pub fn write(name: &str, text: &str) {
    let Some(dir) = folder() else { return };
    let fresh = dir.join(format!("{name}.new"));
    if let Err(e) = fs::write(&fresh, text).and_then(|_| fs::rename(&fresh, dir.join(name))) {
        log(&format!("{name} not saved: {e}"));
    }
}

/// Texts with names of customers are kept encrypted.
pub fn save_secret(name: &str, text: &str) {
    match secrets::protect(text) {
        Some(hidden) => write(name, &hidden),
        None => log(&format!("{name} not saved: Windows refused to encrypt")),
    }
}

pub fn load_secret(name: &str) -> Option<String> {
    secrets::unprotect(read(name)?.trim())
}

/// None on the very first run.
pub fn load() -> Option<Settings> {
    read("settings.txt").map(|t| parse(&t))
}

pub fn save(s: &Settings) {
    // Tests must not change the settings of a real cat on the same computer.
    if cfg!(test) {
        return;
    }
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

fn newer_half(log: &str) -> &str {
    let middle = log.len() / 2;
    log.char_indices().find(|(i, c)| *i >= middle && *c == '\n').map_or("", |(i, _)| &log[i + 1..])
}

/// Problems only. Names and texts of customers are never written here.
pub fn log(line: &str) {
    // Tests must not write into the log of a real cat on the same computer.
    let Some(path) = path(LOG).filter(|_| !cfg!(test)) else { return };
    if fs::metadata(&path).is_ok_and(|m| m.len() > LOG_LIMIT) {
        let old = read(LOG).unwrap_or_default();
        let _ = fs::write(&path, newer_half(&old));
    }
    append(&path, line);
}

/// One write for the whole line: several threads and the guard write into the same file.
fn append(path: &Path, line: &str) {
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(format!("{} {line}\n", unix_now()).as_bytes());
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
            size: 150,
            personal: Watched { on: false, proven: true },
            mail: Some(mail::Account { address: "shop@mail.ru".into(), password: "p=a\"s s".into(), since: 5 }),
            community: Some(community::Account { token: "vk1.a.key".into(), group: 42, name: "Ленина 5 = центр".into(), since: 6 }),
            bot: Some(telegram::Account { token: "1:key".into(), bot: "kuramych_bot".into() }),
            max: Watched { on: true, proven: false },
            browsers: ["Google Chrome", "YandexBrowser.X1=", "", "", "Firefox-308046B0AF4A39CB"].map(String::from),
        };
        let text = print(&full).unwrap();
        assert!(!text.contains("vk1.a.key") && !text.contains("p=a") && !text.contains("1:key"), "secrets are encrypted");
        for s in [full, Settings::default()] {
            assert_eq!(parse(&print(&s).unwrap()), s);
        }
    }

    #[test]
    fn lines_of_several_threads_do_not_mix() {
        let path = std::env::temp_dir().join(format!("kuramych-log-{}", std::process::id()));
        std::thread::scope(|s| {
            for name in ["первый", "второй", "третий"] {
                let path = &path;
                s.spawn(move || (0..200).for_each(|_| append(path, name)));
            }
        });
        let text = fs::read_to_string(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let whole = |l: &str| l.split_once(' ').is_some_and(|(t, name)| t.parse::<i64>().is_ok() && ["первый", "второй", "третий"].contains(&name));
        assert_eq!((text.lines().count(), text.lines().filter(|l| whole(l)).count()), (600, 600));
    }

    #[test]
    fn a_long_log_keeps_its_end() {
        assert_eq!(newer_half("один\nдва\nтри\nчетыре\n"), "четыре\n");
        assert_eq!(newer_half("no line ends"), "");
    }

    #[test]
    fn broken_settings_fall_back_to_defaults() {
        assert_eq!(parse("corner=abc\nsize=7000\nwhat\n=\nsound\nmail=a@b.ru\nmail_password=\nvk_key="), Settings::default());
    }

    #[test]
    fn a_password_that_cannot_be_read_is_not_forgotten() {
        let s = parse("mail=a@b.ru\nmail_password=zz\nvk_key=0011\ntelegram_key=0011");
        assert_eq!(s.mail.as_ref().map(|m| m.password.as_str()), Some(""));
        assert_eq!(s.community.as_ref().map(|c| c.token.as_str()), Some(""));
        assert_eq!(s.bot.as_ref().map(|b| b.token.as_str()), Some(""));
        let again = parse(&print(&s).unwrap());
        assert!(again.mail.is_some() && again.community.is_some() && again.bot.is_some());
    }
}
