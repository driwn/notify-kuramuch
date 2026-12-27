//! New versions. Once an hour the cat asks GitHub for the latest release and shows a button. A click
//! downloads the exe, compares its checksum, puts it in place of this one and starts it. The old exe
//! stays next to it and watches: if the new one does not get going, it puts itself back.
use crate::{crash, http, paint::Painter, settings, stage::Stage, text::unix_now};
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{CloseHandle, WAIT_OBJECT_0},
    Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE},
    System::Threading::*,
};

const API: (&str, &str) = ("api.github.com", "/repos/driwn/notify-kuramuch/releases/latest");
const SITE: &str = "github.com";
const FILES: &str = "/driwn/notify-kuramuch/releases/download/";
pub const PAGE: &str = "https://github.com/driwn/notify-kuramuch/releases/latest";
const ASSET: &str = "kuramych.exe";
const LARGEST: usize = 64 * 1024 * 1024;

/// Exists while a new version is on trial: the time and the version.
const TRIAL: &str = "updating.txt";
/// The version that did not get going here. It is not offered again.
const REFUSED: &str = "update-refused.txt";
/// The new version has settled when it has been running for so long.
pub const SETTLED: Duration = Duration::from_secs(20);
const PATIENCE: Duration = Duration::from_secs(90);
/// What `--check` answers. Every later version has to answer the same, or it will not be installed.
pub const SOUND: i32 = 77;

type Version = [u32; 3];

#[derive(Clone, PartialEq, Debug)]
pub struct Release {
    version: Version,
    path: String,
    size: usize,
    sha256: String,
}

/// What the background threads tell the window.
pub enum Step {
    /// The hourly answer: there is something newer, or nothing.
    Checked(Option<Release>),
    /// The new exe is in place and will start as soon as this one ends.
    Ready,
    Failed(String),
}

fn version(s: &str) -> Option<Version> {
    let mut parts = s.trim().trim_start_matches('v').split('.').map(|p| p.parse().ok());
    let all = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(all)
}

fn name(v: Version) -> String {
    v.map(|n| n.to_string()).join(".")
}

impl Release {
    pub fn name(&self) -> String {
        name(self.version)
    }

    /// Only our own file, and only with a checksum to compare.
    fn parse(json: &str) -> Option<Self> {
        let v: Value = serde_json::from_str(json).ok()?;
        let file = v["assets"].as_array()?.iter().find(|a| a["name"] == ASSET)?;
        let path = file["browser_download_url"].as_str()?.strip_prefix("https://")?.strip_prefix(SITE)?;
        let sha256 = file["digest"].as_str()?.strip_prefix("sha256:")?.to_ascii_lowercase();
        let size = file["size"].as_u64()? as usize;
        let sane = path.starts_with(FILES) && !path.contains("..") && sha256.len() == 64 && (1..=LARGEST).contains(&size);
        sane.then_some(Self { version: version(v["tag_name"].as_str()?)?, path: path.into(), size, sha256 })
    }

    fn is_news(&self, refused: Option<Version>) -> bool {
        version(env!("CARGO_PKG_VERSION")).is_some_and(|now| self.version > now) && refused != Some(self.version)
    }

    fn matches(&self, file: &[u8]) -> bool {
        file.len() == self.size && file.starts_with(b"MZ") && sha256(file) == self.sha256
    }
}

fn sha256(bytes: &[u8]) -> String {
    let mut out = [0u8; 32];
    let done = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, bytes, &mut out) };
    if done.is_err() {
        return String::new();
    }
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// Asks for the latest release. None when this version is the latest.
pub fn check() -> Result<Option<Release>, String> {
    sweep();
    let (status, body) = http::get(API.0, API.1, LARGEST).map_err(|e| format!("no connection ({:08X})", e.code().0))?;
    if status != 200 {
        return Err(format!("GitHub answered {status}"));
    }
    let release = Release::parse(&String::from_utf8_lossy(&body)).ok_or("the release has no file for this program")?;
    let refused = settings::read(REFUSED).and_then(|v| version(&v));
    Ok(Some(release).filter(|r| r.is_news(refused)))
}

/// Downloads the release and puts it in place of this exe. After that the program has to end.
pub fn fetch(release: &Release) -> Result<(), String> {
    let (status, file) = http::get(SITE, &release.path, release.size + 1).map_err(|e| format!("download broke off ({:08X})", e.code().0))?;
    if status != 200 {
        return Err(format!("GitHub answered {status} to the download"));
    }
    if !release.matches(&file) {
        return Err(format!("the downloaded file is damaged, {} of {} bytes", file.len(), release.size));
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    install(&exe, &file, &release.name(), std::process::id())
}

/// Next to the exe: where the new one is prepared and where the old one waits.
fn neighbours(exe: &Path) -> (PathBuf, PathBuf) {
    (exe.with_extension("new.exe"), exe.with_extension("old.exe"))
}

/// Removes what earlier updates have left.
fn sweep() {
    if settings::read(TRIAL).is_none() {
        if let Ok(exe) = std::env::current_exe() {
            let (new, old) = neighbours(&exe);
            let _ = (fs::remove_file(new), fs::remove_file(old));
        }
    }
}

/// Antivirus programs hold a fresh file for a moment.
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut done = fs::rename(from, to);
    for _ in 0..10 {
        if done.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
        done = fs::rename(from, to);
    }
    done
}

fn ended(child: &mut Child, time: Duration) -> Option<Option<i32>> {
    let end = Instant::now() + time;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.code()),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(200)),
            _ => return None,
        }
    }
}

/// Swaps the files. A running exe can be renamed, only not overwritten. `cat` is the process to wait for.
fn install(exe: &Path, file: &[u8], version: &str, cat: u32) -> Result<(), String> {
    let (new, old) = neighbours(exe);
    let step = |what: &'static str| move |e: std::io::Error| format!("{what}: {e}");
    let prepare = || -> Result<(), String> {
        let mut f = fs::File::create(&new).map_err(step("cannot write next to the program"))?;
        f.write_all(file).and_then(|_| f.sync_all()).map_err(step("cannot write next to the program"))?;
        drop(f);
        // It must at least start and draw here, before anything is touched.
        let mut trial = Command::new(&new).arg("--check").spawn().map_err(step("the new version does not start"))?;
        let answer = ended(&mut trial, Duration::from_secs(20));
        if answer != Some(Some(SOUND)) {
            let _ = trial.kill();
            let _ = trial.wait();
            return Err(format!("the new version failed its check: {answer:?}"));
        }
        if old.exists() {
            fs::remove_file(&old).map_err(step("the old copy is busy"))?;
        }
        rename(exe, &old).map_err(step("cannot move the program aside"))
    };
    if let Err(e) = prepare() {
        discard(&new);
        return Err(e);
    }
    settings::write(TRIAL, &format!("{}\t{version}", unix_now()));
    let started = rename(&new, exe).and_then(|_| Command::new(&old).arg("--trial").arg(cat.to_string()).arg(exe).arg(version).spawn());
    if let Err(e) = started {
        let _ = rename(exe, &new);
        let _ = rename(&old, exe);
        discard(&new);
        settings::remove(TRIAL);
        return Err(format!("cannot put the new version in place: {e}"));
    }
    Ok(())
}

/// Deletes a file that may still be held for a moment.
fn discard(file: &Path) {
    for _ in 0..10 {
        if fs::remove_file(file).is_ok() || !file.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// A new version has just been put in place and has not settled yet: the watcher answers for it.
pub fn on_trial() -> bool {
    let since = settings::read(TRIAL).and_then(|t| t.split('\t').next()?.parse::<i64>().ok());
    since.is_some_and(|t| (0..180).contains(&(unix_now() - t)))
}

/// The cat has been running long enough, there is no way back any more.
pub fn settled() {
    if let Some(trial) = settings::read(TRIAL) {
        settings::remove(TRIAL);
        settings::log(&format!("updated to {}", trial.split('\t').nth(1).unwrap_or("?")));
    }
}

/// The version that was put back, told once after the start.
pub fn came_back() -> bool {
    let told = settings::read(REFUSED).is_some_and(|t| t.ends_with('\n'));
    if told {
        settings::write(REFUSED, settings::read(REFUSED).unwrap_or_default().trim());
    }
    told
}

/// Waits for the end of the old cat, stops it if it hangs.
fn wait_for(cat: u32) {
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, cat) else { return };
        if WaitForSingleObject(h, 60_000) != WAIT_OBJECT_0 {
            settings::log("update: the old version did not end by itself");
            let _ = TerminateProcess(h, 0);
            WaitForSingleObject(h, 5_000);
        }
        let _ = CloseHandle(h);
    }
}

/// The old exe as a second process: starts the new one and puts itself back if that does not get going.
pub fn trial(cat: u32, exe: &Path, version: &str) {
    wait_for(cat);
    // The engine of the cat's own window needs a moment to end too.
    std::thread::sleep(Duration::from_secs(2));
    crash::forget_closing(); // that was the old one
    settings::write(TRIAL, &format!("{}\t{version}", unix_now()));
    let reason = match Command::new(exe).spawn() {
        Err(e) => format!("does not start: {e}"),
        Ok(mut new) => {
            let end = Instant::now() + PATIENCE;
            loop {
                if settings::read(TRIAL).is_none() {
                    return;
                }
                if let Some(code) = ended(&mut new, Duration::ZERO) {
                    if crash::closed_on_purpose() {
                        return settings::remove(TRIAL);
                    }
                    break format!("ended with {:08X}", code.unwrap_or(0));
                }
                if Instant::now() >= end {
                    let _ = new.kill();
                    let _ = new.wait();
                    break "hangs".into();
                }
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    };
    settings::log(&format!("update: {version} {reason}, the old version is back"));
    let (new, old) = neighbours(exe);
    // The new exe may be gone altogether, antivirus programs do that.
    discard(&new);
    if exe.exists() {
        let _ = rename(exe, &new);
    }
    if let Err(e) = rename(&old, exe) {
        settings::log(&format!("update: cannot put the old version back: {e}"));
    }
    settings::write(REFUSED, &format!("{version}\n"));
    settings::remove(TRIAL);
    if let Err(e) = Command::new(if exe.exists() { exe } else { &old }).spawn() {
        settings::log(&format!("update: the old version does not start: {e}"));
    }
}

/// `--check`: can this exe start and draw on this PC?
pub fn probe() -> bool {
    Painter::new(1.0).and_then(|p| p.paint(&Stage::default(), Instant::now(), false)).is_ok()
}

#[cfg(test)]
impl Release {
    pub fn sample(version: Version) -> Self {
        Self { version, path: String::new(), size: 0, sha256: String::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{
        core::{w, PCWSTR},
        Win32::{
            Foundation::{HWND, LPARAM, WPARAM},
            UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_CLOSE},
        },
    };

    fn answer(tag: &str, url: &str, digest: &str) -> String {
        format!(
            r#"{{"tag_name":"{tag}","assets":[{{"name":"notes.txt"}},{{"name":"kuramych.exe","size":4,"digest":"{digest}","browser_download_url":"{url}"}}]}}"#
        )
    }

    #[test]
    fn only_our_own_newer_file_is_offered() {
        let url = "https://github.com/driwn/notify-kuramuch/releases/download/v99.1.0/kuramych.exe";
        let digest = format!("sha256:{}", sha256(b"MZ12"));
        let r = Release::parse(&answer("v99.1.0", url, &digest)).unwrap();
        assert_eq!((r.name().as_str(), r.path.as_str()), ("99.1.0", "/driwn/notify-kuramuch/releases/download/v99.1.0/kuramych.exe"));
        assert!(r.is_news(None) && !r.is_news(Some([99, 1, 0])) && r.is_news(Some([99, 0, 0])));
        assert!(r.matches(b"MZ12") && !r.matches(b"MZ13") && !r.matches(b"MZ1"));
        for old in ["v1.0.0", concat!("v", env!("CARGO_PKG_VERSION"))] {
            assert!(!Release::parse(&answer(old, url, &digest)).unwrap().is_news(None), "{old}");
        }
        for (tag, url, digest) in [
            ("beta", url, digest.as_str()),
            ("v2.0", url, &digest),
            ("v99.1.0", "https://example.com/driwn/notify-kuramuch/releases/download/v99.1.0/kuramych.exe", &digest),
            ("v99.1.0", "http://github.com/driwn/notify-kuramuch/releases/download/v99.1.0/kuramych.exe", &digest),
            ("v99.1.0", "https://github.com/driwn/notify-kuramuch/releases/download/../../../other/kuramych.exe", &digest),
            ("v99.1.0", url, ""),
            ("v99.1.0", url, "md5:00"),
        ] {
            assert_eq!(Release::parse(&answer(tag, url, digest)), None, "{tag} {url} {digest}");
        }
        assert_eq!(Release::parse("{}").or(Release::parse("<html>")), None);
        assert!(version("1.10.0") > version("1.9.9"));
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    #[ignore = "needs the internet"]
    fn online_the_latest_release_can_be_downloaded() {
        let (status, body) = http::get(API.0, API.1, LARGEST).unwrap();
        assert_eq!(status, 200);
        let r = Release::parse(&String::from_utf8_lossy(&body)).unwrap();
        let (status, file) = http::get(SITE, &r.path, r.size + 1).unwrap();
        assert!(status == 200 && r.matches(&file), "{r:?}: {status}, {} bytes", file.len());
        assert_eq!(http::get(SITE, "/driwn/notify-kuramuch/releases/download/v0.0.0/kuramych.exe", 1000).unwrap().0, 404);
    }

    const SWAP: &str = "KURAMYCH_SWAP";

    fn cat() -> Option<HWND> {
        unsafe { FindWindowW(w!("Kotik"), PCWSTR::null()) }.ok()
    }

    fn until(what: &str, seconds: u64, done: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(seconds);
        while !done() {
            assert!(Instant::now() < end, "{what}: {}", settings::read(settings::LOG).unwrap_or_default());
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn close_the_cat() {
        until("the cat is there", 20, || cat().is_some());
        std::thread::sleep(Duration::from_secs(1));
        unsafe { PostMessageW(cat().unwrap(), WM_CLOSE, WPARAM(0), LPARAM(0)) }.unwrap();
        until("the cat has gone", 20, || cat().is_none());
    }

    /// Real programs, real files: a good version stays, a bad one is replaced by the old one.
    #[test]
    #[ignore = "a minute, starts real cats: cargo build --release, then cargo test --release swaps -- --ignored --nocapture"]
    fn swaps_itself_and_comes_back() {
        let Some(dir) = std::env::var_os(SWAP).map(PathBuf::from) else {
            assert!(cat().is_none() && !settings::autostart(), "a cat lives here, he must not be touched");
            let dir = std::env::temp_dir().join(format!("kuramych-swap-{}", std::process::id()));
            fs::create_dir_all(dir.join("Kotik")).unwrap();
            fs::write(dir.join("Kotik").join("settings.txt"), "sound=0\n").unwrap();
            let me = Command::new(std::env::current_exe().unwrap())
                .args(["update::tests::swaps_itself_and_comes_back", "--exact", "--ignored", "--nocapture"])
                .envs([(SWAP, &dir), ("APPDATA", &dir), ("LOCALAPPDATA", &dir)])
                .status();
            println!("{}", fs::read_to_string(dir.join("Kotik").join("kotik.log")).unwrap_or_default());
            assert!(me.unwrap().success());
            return fs::remove_dir_all(&dir).unwrap();
        };
        let real = fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("target/release/kuramych.exe")).unwrap();
        let exe = dir.join("Кот на точке.exe");
        let (new, old) = neighbours(&exe);
        fs::write(&exe, &real).unwrap();
        let is = |file: &[u8]| fs::read(&exe).is_ok_and(|now| now == file);
        // Stands for the old cat that is about to end.
        let ending = || Command::new("ping").args(["-n", "3", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap().id();

        let refused = install(&exe, b"MZ, but not a program", "98.0.0", 0).unwrap_err();
        assert!(is(&real) && !new.exists() && !old.exists() && !on_trial(), "nothing has changed: {refused}");

        let good = [&real[..], b"good"].concat();
        install(&exe, &good, "98.0.1", ending()).unwrap();
        assert!(on_trial() && is(&good));
        assert!(fs::read(format!("{}:Zone.Identifier", exe.display())).is_err(), "no mark of the web, so Windows asks nothing");
        until("the new version settles", 60, || settings::read(TRIAL).is_none());
        assert!(is(&good) && settings::read(REFUSED).is_none());
        close_the_cat();

        // Draws, but cannot run: the name of its mutex is not allowed.
        let mut bad = good.clone();
        let mutex: Vec<u8> = "KotikNotifier".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let at = bad.windows(mutex.len()).position(|w| w == mutex).unwrap();
        bad[at + 10] = b'\\';
        install(&exe, &bad, "98.0.2", ending()).unwrap();
        assert!(is(&bad));
        until("the old version is back", 60, || settings::read(REFUSED).is_some_and(|v| v.trim() == "98.0.2") && !on_trial());
        close_the_cat();
        assert!(is(&good) && !old.exists());

        // Starts and crashes a moment later. The guard and the watcher must not both start a cat.
        let crashing = [&real[..], b"crashing"].concat();
        install(&exe, &crashing, "98.0.3", ending()).unwrap();
        until("the new version is there", 30, || cat().is_some());
        std::thread::sleep(Duration::from_secs(3));
        unsafe {
            let mut id = 0;
            GetWindowThreadProcessId(cat().unwrap(), Some(&mut id));
            let process = OpenProcess(PROCESS_TERMINATE, false, id).unwrap();
            TerminateProcess(process, 0xC000_0005).unwrap();
            let _ = CloseHandle(process);
        }
        until("the old version is back again", 60, || settings::read(REFUSED).is_some_and(|v| v.trim() == "98.0.3") && !on_trial());
        close_the_cat();
        std::thread::sleep(Duration::from_secs(3));
        let log = settings::read(settings::LOG).unwrap();
        assert!(is(&good) && cat().is_none() && log.contains("its watcher decides"), "{log}");
        assert_eq!(log.matches(" start ").count(), 4, "every cat that can run was started once: {log}");
    }
}
