//! A text about the state of the program that an employee can copy and send. It must fit into one
//! message of any messenger, and must not contain customers, addresses, passwords or keys.
use crate::{
    clipboard,
    crash::{self, Crash, VERSION},
    inbox::Source,
    registry,
    settings::{self, Settings},
    text::{local_time, unix_now},
    web, wizard,
};
use std::mem::size_of;
use windows::{
    core::{w, HSTRING},
    Win32::{
        Foundation::{CloseHandle, HWND},
        System::{Diagnostics::ToolHelp::*, ProcessStatus::*, Registry::HKEY_LOCAL_MACHINE, Threading::*},
        UI::{HiDpi::GetDpiForSystem, WindowsAndMessaging::*},
    },
};

const NEW: &str = ", входа ещё не было";
/// The shortest limit is that of MAX: 4000 characters.
const LIMIT: usize = 3500;

/// On the yellow card after a crash.
pub const CRASHED: &str = "Я вылетел, но уже снова слежу.";
pub const CLICK: &str = "Нажмите сюда, скопирую отчёт об ошибке";
pub const COPIED: &str = "Отчёт скопирован. Вставьте его в сообщение владельцу: Ctrl и V одновременно.";

pub fn private_bytes() -> i64 {
    let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    let _ = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, size) };
    c.PrivateUsage as i64
}

/// A process and all it has started: how many, and MB in RAM not shared with others.
pub fn family(root: u32) -> (usize, f64) {
    if root == 0 {
        return (0, 0.0);
    }
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return (0, 0.0) };
        let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut all = Vec::new();
        let mut more = Process32FirstW(snap, &mut p).is_ok();
        while more {
            all.push((p.th32ProcessID, p.th32ParentProcessID));
            more = Process32NextW(snap, &mut p).is_ok();
        }
        let _ = CloseHandle(snap);
        let mut mine = vec![root];
        let mut next = 0;
        while next < mine.len() {
            let parent = mine[next];
            next += 1;
            mine.extend(all.iter().filter(|(id, of)| *of == parent && *id != parent).map(|(id, _)| *id));
            mine.truncate(200);
        }
        let ram = mine.iter().map(|id| {
            let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, *id) else { return 0 };
            // Older versions of Windows 10 do not tell the private part.
            let mut c = PROCESS_MEMORY_COUNTERS_EX2::default();
            let _ = GetProcessMemoryInfo(h, (&raw mut c).cast(), size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32);
            let _ = CloseHandle(h);
            c.PrivateWorkingSetSize
        });
        (mine.len(), ram.sum::<usize>() as f64 / 1_048_576.0)
    }
}

fn span(seconds: i64) -> String {
    match (seconds / 3600, seconds / 60) {
        (0, 0) => format!("{seconds} с"),
        (0, m) => format!("{m} мин"),
        (h, m) => format!("{h} ч {} мин", m % 60),
    }
}

fn windows_version() -> String {
    let path = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion";
    let build = registry::get_text(HKEY_LOCAL_MACHINE, path, "CurrentBuild").unwrap_or_default();
    let name = if build.parse().unwrap_or(0) >= 22000 { 11 } else { 10 };
    format!("Windows {name} ({build}.{})", registry::get_number(HKEY_LOCAL_MACHINE, path, "UBR").unwrap_or(0))
}

/// Addresses and names of bots may be in answers of servers.
fn clean(line: &str) -> String {
    let line = if line.contains("panic") { crash::without_quotes(line) } else { line.to_owned() };
    line.split(' ').map(|w| if w.contains('@') { "…@…" } else { w }).collect::<Vec<_>>().join(" ")
}

/// Every source: how it is watched and what is wrong. `notes` is None when no cat is running.
fn sources(s: &Settings, notes: Option<&[Option<String>; Source::COUNT]>) -> String {
    let window = |w: settings::Watched| w.on.then(|| format!("своё окно{}", if w.proven { "" } else { NEW }));
    let ways = Source::ALL.map(|source| {
        let way = match source {
            Source::Personal => window(s.personal),
            Source::Community => s.community.as_ref().map(|_| "ключ".into()),
            Source::Mail => s.mail.as_ref().map(|_| "пароль".into()),
            Source::Telegram => s.bot.as_ref().map(|_| "бот".into()),
            Source::Max => window(s.max),
        };
        let state = match (&way, notes.map(|n| n[source as usize].as_deref())) {
            (None, _) => "не слежу".into(),
            (Some(way), None) => way.clone(),
            (Some(way), Some(None)) if way.ends_with(NEW) => way.clone(),
            (Some(way), Some(None)) => format!("{way}, вижу"),
            (Some(way), Some(Some(note))) => format!("{way}, НЕ ВИЖУ: {}", clean(note)),
        };
        let chosen = way.and_then(|_| crate::browsers::find(&s.browsers[source as usize]));
        let place = chosen.map_or(String::new(), |b| format!(", карточки открываю в {}", b.name));
        format!("{}: {state}{place}\n", source.label())
    });
    ways.concat()
}

fn crashes(list: &[Crash]) -> String {
    if list.is_empty() {
        return "Вылетов не было\n".into();
    }
    let mut out = String::from("Вылеты:\n");
    for (i, c) in list.iter().enumerate() {
        out += &format!("{}, {}, работал {}, код {:08X}\n", local_time(c.at), c.version, span(c.lived), c.code);
        // The newest one in detail.
        if i == 0 {
            out += &format!("{}\n", if c.words.is_empty() { "без подробностей" } else { &c.words });
        }
    }
    out
}

/// Lines of the log with the time readable for people, the newest that fit.
fn journal(log: &str, room: usize) -> String {
    let mut lines = Vec::new();
    let mut left = room;
    for line in log.lines().rev() {
        let line = match line.split_once(' ').and_then(|(time, rest)| Some((time.parse::<i64>().ok()?, rest))) {
            Some((time, rest)) => format!("{} {}\n", local_time(time), clean(rest)),
            // The second line of a panic in logs of older versions.
            None => format!("{}\n", clean(&crash::without_quotes(line))),
        };
        let size = line.chars().count();
        if size > left {
            break;
        }
        left -= size;
        lines.push(line);
    }
    lines.reverse();
    lines.concat()
}

fn compose(s: &Settings, notes: Option<&[Option<String>; Source::COUNT]>, list: &[Crash], log: &str) -> String {
    let scale = unsafe { GetDpiForSystem() } * 100 / 96;
    let mut out =
        format!("Отчёт Мистера Курамыча {VERSION}\n{}, {}, экран {scale}%, размер {}%\n", local_time(unix_now()), windows_version(), s.size);
    if let Some(age) = crash::age() {
        let window = if wizard::window().is_some() { "открыто" } else { "закрыто" };
        let memory = private_bytes() as f64 / 1_048_576.0;
        out += &format!("Работаю {}, память {memory:.1} МБ, окно настройки {window}\n", span(age.as_secs() as i64));
    }
    out += &web::about().unwrap_or_default();
    out += &format!("\n{}\n{}\nЖурнал:\n", sources(s, notes), crashes(list));
    let room = LIMIT.saturating_sub(out.chars().count());
    out + &journal(log, room)
}

pub fn text(s: &Settings, notes: Option<&[Option<String>; Source::COUNT]>) -> String {
    compose(s, notes, &crash::history(), &settings::read(settings::LOG).unwrap_or_default())
}

/// Copies the report. After that the crash counts as reported.
pub fn copy(owner: HWND, s: &Settings, notes: Option<&[Option<String>; Source::COUNT]>) -> bool {
    let done = clipboard::copy(owner, &text(s, notes));
    match &done {
        Ok(()) => crash::seen(),
        Err(e) => settings::log(&format!("report not copied: {e}")),
    }
    done.is_ok()
}

/// For the time when there is no cat on the screen.
pub fn offer(what: &str) {
    let title = w!("Мистер Курамыч");
    let ask = HSTRING::from(format!("{what}\n\nСкопировать отчёт об ошибке, чтобы отправить его владельцу?"));
    unsafe {
        if MessageBoxW(HWND::default(), &ask, title, MB_YESNO | MB_ICONERROR | MB_SETFOREGROUND) == IDYES {
            let copied = copy(HWND::default(), &settings::load().unwrap_or_default(), None);
            let answer = HSTRING::from(if copied {
                COPIED
            } else {
                "Не получилось скопировать. Сфотографируйте экран."
            });
            MessageBoxW(HWND::default(), &answer, title, MB_OK | MB_SETFOREGROUND);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{community, mail, settings::Watched, telegram};

    fn full() -> Settings {
        Settings {
            personal: Watched { on: true, proven: true },
            mail: Some(mail::Account { address: "shop@mail.ru".into(), password: "secret-1".into(), since: 0 }),
            community: Some(community::Account { token: "secret-2".into(), group: 77_001, name: "Копицентр".into(), since: 0 }),
            bot: Some(telegram::Account { token: "secret-3".into(), bot: "shop_bot".into() }),
            max: Watched { on: true, proven: false },
            ..Default::default()
        }
    }

    fn crash(words: &str) -> Crash {
        Crash { at: 1_798_299_957, version: "0.1.0 (abc)".into(), lived: 8100, code: 0xC000_0005, words: words.into() }
    }

    #[test]
    fn tells_what_is_wrong_and_nothing_private() {
        let mut notes: [Option<String>; Source::COUNT] = Default::default();
        notes[Source::Mail as usize] = Some("почта отказала: shop@mail.ru is blocked".into());
        let log = "1798299957 Mail: no user <shop@mail.ru> here\n1798299958 panic: panicked at src\\a.rs:1:\nindex 1 of `Анна`\n";
        let t = compose(&full(), Some(&notes), &[crash("C0000005 d2d1.dll+1A"), crash("older")], log);
        for part in [
            VERSION,
            "Windows 1",
            "VK: своё окно, вижу",
            "Почта: пароль, НЕ ВИЖУ: почта отказала: …@… is blocked",
            "Telegram: бот, вижу",
            "MAX: своё окно, входа ещё не было\n",
            "работал 2 ч 15 мин, код C0000005\nC0000005 d2d1.dll+1A",
            "panicked at src\\a.rs:1:\nindex 1 of …",
        ] {
            assert!(t.contains(part), "{part} is missing in:\n{t}");
        }
        for private in ["shop", "secret", "77001", "Копицентр", "Анна", "older"] {
            assert!(!t.contains(private), "{private} is in:\n{t}");
        }
    }

    #[test]
    fn fits_into_one_message() {
        let log: String = (0..5000).map(|i| format!("{} Mail: line {i}\n", 1_798_299_957 + i)).collect();
        let t = compose(&full(), None, &vec![crash(&"x".repeat(1000)); 5], &log);
        assert!(t.chars().count() <= LIMIT && t.contains("line 4999") && !t.contains("line 1\n"), "{}", t.chars().count());
        assert!(t.contains("VK: своё окно\n"), "nothing is claimed while no cat is running");
        assert!(compose(&Settings::default(), None, &[], "").contains("Вылетов не было"));
    }

    #[test]
    fn own_memory_is_measured() {
        let (count, mb) = family(std::process::id());
        assert!(count >= 1 && mb > 0.1, "{count} {mb}");
        assert_eq!(family(0).0, 0);
    }

    #[test]
    #[ignore = "slow, run with: cargo test --release leak_family -- --ignored --nocapture"]
    fn leak_family() {
        crate::leak::check("process list", 70, crate::leak::NO_CACHE, || {
            family(std::process::id());
        });
    }

    #[test]
    fn time_is_told_in_words() {
        assert_eq!((span(40), span(300), span(8100)), ("40 с".into(), "5 мин".into(), "2 ч 15 мин".into()));
    }
}
