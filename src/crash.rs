//! When the program crashes, the reason is written down and a second, tiny process starts it again.
//! That process is this same exe with "--guard": it only waits, so it sees every kind of end.
use crate::{report, settings, text::unix_now, update};
use std::{
    ffi::c_void,
    fmt::{self, Write},
    mem::{size_of, size_of_val},
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::SeqCst},
        OnceLock,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{HSTRING, PCWSTR},
    Win32::{
        Foundation::{CloseHandle, EXCEPTION_ACCESS_VIOLATION, GENERIC_WRITE, HANDLE},
        Storage::FileSystem::*,
        System::{
            Diagnostics::Debug::{AddVectoredExceptionHandler, RtlCaptureStackBackTrace, EXCEPTION_POINTERS},
            LibraryLoader::GetModuleHandleW,
            Memory::{VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_IMAGE},
            Threading::*,
        },
    },
};

/// Version and the commit it was built from: addresses in a report mean something only with it.
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), " (", env!("KURAMYCH_BUILD"), ")");

/// The dying process writes here, the guard reads.
const LAST_WORDS: &str = "crash.txt";
/// The latest crashes, newest first.
const HISTORY: &str = "crashes.txt";
/// Exists until somebody has copied the report.
const UNSEEN: &str = "crash-new.txt";
/// Exists from the moment he is closed on purpose until the next start.
const CLOSING: &str = "closing.txt";
const KEPT: usize = 5;
/// After so many crashes within so many seconds starting again makes no sense.
const TOO_OFTEN: (usize, i64) = (3, 600);

static STARTED: OnceLock<Instant> = OnceLock::new();
/// Full path of LAST_WORDS, prepared in advance: a dying process should not ask for memory.
static PLACE: OnceLock<HSTRING> = OnceLock::new();
static OWN_BASE: AtomicUsize = AtomicUsize::new(0);
static PANICKED: AtomicBool = AtomicBool::new(false);
static BUSY: AtomicBool = AtomicBool::new(false);
static NOTED: AtomicU32 = AtomicU32::new(0);

/// Text of a fixed size. What does not fit is dropped.
struct Paper {
    text: [u8; 1000],
    len: usize,
}

impl Write for Paper {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for c in s.chars() {
            let room = &mut self.text[self.len..];
            if c.len_utf8() > room.len() {
                break;
            }
            self.len += c.encode_utf8(room).len();
        }
        Ok(())
    }
}

impl Paper {
    fn new() -> Self {
        Self { text: [0; 1000], len: 0 }
    }

    /// "d2d1.dll+1A2B". No calls that may wait for a lock of the program loader.
    fn address(&mut self, address: usize, last_base: &mut usize) {
        let mut m = MEMORY_BASIC_INFORMATION::default();
        let found = unsafe { VirtualQuery(Some(address as *const c_void), &mut m, size_of_val(&m)) };
        if found == 0 || m.Type != MEM_IMAGE {
            let _ = write!(self, " ?{address:X}");
            return;
        }
        let base = m.AllocationBase as usize;
        if base != *last_base {
            *last_base = base;
            let name = if base == OWN_BASE.load(SeqCst) { Some("kuramych") } else { unsafe { library_name(base as *const u8) } };
            let _ = write!(self, " {}", name.unwrap_or("?"));
        }
        let _ = write!(self, "+{:X}", address - base);
    }

    /// Where the program was, from the innermost call.
    fn stack(&mut self) {
        let mut frames = [std::ptr::null_mut(); 40];
        let n = unsafe { RtlCaptureStackBackTrace(1, &mut frames, None) } as usize;
        let _ = write!(self, " |");
        let mut base = 0;
        frames[..n].iter().for_each(|f| self.address(*f as usize, &mut base));
    }

    fn save(&self) {
        let Some(place) = PLACE.get() else { return };
        unsafe {
            let file =
                CreateFileW(PCWSTR(place.as_ptr()), GENERIC_WRITE.0, FILE_SHARE_READ, None, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, HANDLE::default());
            if let Ok(file) = file {
                let _ = WriteFile(file, Some(&self.text[..self.len]), None, None);
                let _ = CloseHandle(file);
            }
        }
    }
}

/// The name a loaded library gives itself in its table of exports (64-bit images).
unsafe fn library_name(base: *const u8) -> Option<&'static str> {
    let number = |at: usize| (base.add(at) as *const u32).read_unaligned() as usize;
    let header = number(0x3C);
    let exports = number(header + 24 + 112);
    if exports == 0 {
        return None;
    }
    let name = base.add(number(exports + 12));
    let len = (0..40).find(|i| *name.add(*i) == 0)?;
    std::str::from_utf8(std::slice::from_raw_parts(name, len)).ok()
}

/// Windows calls this on every fault, before anybody handles it. A handled one does no harm: the
/// note is read only if the program dies.
unsafe extern "system" fn on_fault(info: *mut EXCEPTION_POINTERS) -> i32 {
    const GO_ON: i32 = 0;
    let r = &*(*info).ExceptionRecord;
    let code = r.ExceptionCode.0 as u32;
    // Lower codes are everyday messages between parts of Windows.
    if code >> 28 != 0xC || PANICKED.load(SeqCst) || NOTED.load(SeqCst) >= 20 || BUSY.swap(true, SeqCst) {
        return GO_ON;
    }
    NOTED.fetch_add(1, SeqCst);
    let mut p = Paper::new();
    let _ = write!(p, "{code:08X}");
    p.address(r.ExceptionAddress as usize, &mut 0);
    if r.ExceptionCode == EXCEPTION_ACCESS_VIOLATION {
        let kind = ["read", "write"].get(r.ExceptionInformation[0]).unwrap_or(&"run");
        let _ = write!(p, " {kind} {:X}", r.ExceptionInformation[1]);
    }
    p.stack();
    p.save();
    BUSY.store(false, SeqCst);
    GO_ON
}

/// Panic messages may quote the text they are about, and that may be a customer's.
pub fn without_quotes(message: &str) -> String {
    let quote = |c| matches!(c, '`' | '"' | '\'');
    match (message.find(quote), message.rfind(quote)) {
        (Some(a), Some(b)) => format!("{}…{}", &message[..a], &message[b + 1..]),
        _ => message.to_owned(),
    }
}

fn on_panic(info: &std::panic::PanicHookInfo) {
    PANICKED.store(true, SeqCst);
    let message = info.payload().downcast_ref::<&str>().copied().or(info.payload().downcast_ref::<String>().map(String::as_str)).unwrap_or("");
    let place = info.location().map_or(String::new(), |l| format!("{}:{}", l.file(), l.line()));
    let text = format!("panic {place} {}", without_quotes(message).replace('\n', " "));
    let mut p = Paper::new();
    let _ = write!(p, "{}", text.chars().take(200).collect::<String>());
    p.stack();
    p.save();
    settings::log(&text);
}

/// From now on the reason of a crash is written down.
pub fn listen() {
    if let Some(path) = settings::path(LAST_WORDS) {
        let _ = PLACE.set(HSTRING::from(path.as_os_str()));
    }
    unsafe {
        OWN_BASE.store(GetModuleHandleW(None).map_or(0, |m| m.0 as usize), SeqCst);
        AddVectoredExceptionHandler(1, Some(on_fault));
    }
    std::panic::set_hook(Box::new(on_panic));
}

/// The cat starts: forgets old last words and calls the guard.
pub fn start() {
    let _ = STARTED.set(Instant::now());
    settings::log(&format!("start {VERSION}"));
    settings::remove(LAST_WORDS);
    forget_closing();
    let guard = std::env::current_exe().and_then(|exe| Command::new(exe).args(["--guard", &std::process::id().to_string()]).spawn());
    if let Err(e) = guard {
        settings::log(&format!("no guard: {e}"));
    }
}

/// He was closed on purpose: whatever happens from now on, the guard must not start him again.
pub fn closing() {
    settings::write(CLOSING, "");
}

pub fn closed_on_purpose() -> bool {
    settings::path(CLOSING).is_some_and(|p| p.exists())
}

pub fn forget_closing() {
    settings::remove(CLOSING);
}

/// The end without the last steps of libraries: threads still at work may crash in them.
pub fn leave() -> ! {
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::exit(0)
}

/// For how long the cat has been running, None in other processes.
pub fn age() -> Option<Duration> {
    STARTED.get().map(Instant::elapsed)
}

#[derive(Clone, PartialEq, Debug)]
pub struct Crash {
    pub at: i64,
    pub version: String,
    /// Seconds from the start to the crash.
    pub lived: i64,
    pub code: u32,
    pub words: String,
}

fn print(list: &[Crash]) -> String {
    list.iter().map(|c| format!("{}\t{}\t{}\t{:08X}\t{}\n", c.at, c.version, c.lived, c.code, c.words.replace(['\r', '\n', '\t'], " "))).collect()
}

fn parse(text: &str) -> Vec<Crash> {
    let one = |line: &str| {
        let mut f = line.splitn(5, '\t');
        Some(Crash {
            at: f.next()?.parse().ok()?,
            version: f.next()?.into(),
            lived: f.next()?.parse().ok()?,
            code: u32::from_str_radix(f.next()?, 16).ok()?,
            words: f.next()?.into(),
        })
    };
    text.lines().filter_map(one).collect()
}

/// The latest crashes, newest first.
pub fn history() -> Vec<Crash> {
    parse(&settings::read(HISTORY).unwrap_or_default())
}

/// There was a crash and nobody has copied the report yet.
pub fn unseen() -> bool {
    settings::path(UNSEEN).is_some_and(|p| p.exists())
}

pub fn seen() {
    settings::remove(UNSEEN);
}

/// Errors of Windows, but not a closed session. The task manager and our own exit use small codes.
fn is_crash(code: u32) -> bool {
    const LOGOFF: [u32; 2] = [0xC000_013A, 0xC000_0142];
    code >> 28 == 0xC && !LOGOFF.contains(&code)
}

fn too_often(list: &[Crash], now: i64) -> bool {
    list.get(TOO_OFTEN.0 - 1).is_some_and(|c| now - c.at < TOO_OFTEN.1)
}

/// The second process: waits for the end of the first one. True when the cat must be started again.
fn outlive(id: u32) -> bool {
    let born = Instant::now();
    let mut code = 0;
    unsafe {
        let Ok(cat) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, id) else { return false };
        // It will sleep for days, so its memory goes back to Windows.
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
        WaitForSingleObject(cat, INFINITE);
        let _ = GetExitCodeProcess(cat, &mut code);
        let _ = CloseHandle(cat);
    }
    if !is_crash(code) {
        return false;
    }
    let words = settings::read(LAST_WORDS).unwrap_or_default();
    if closed_on_purpose() {
        settings::log(&format!("crash {code:08X} while closing, not started again: {words}"));
        return false;
    }
    let crash = Crash { at: unix_now(), version: VERSION.into(), lived: born.elapsed().as_secs() as i64, code, words };
    settings::log(&format!("crash {code:08X}"));
    let mut list = history();
    list.insert(0, crash);
    list.truncate(KEPT);
    settings::write(HISTORY, &print(&list));
    settings::write(UNSEEN, "");
    if update::on_trial() {
        settings::log("a new version on trial, its watcher decides");
        return false;
    }
    if too_often(&list, unix_now()) {
        settings::log("too many crashes, not started again");
        report::offer("Я несколько раз подряд вылетел и больше не запускаюсь.");
        return false;
    }
    true
}

pub fn guard(id: u32) {
    if outlive(id) {
        std::thread::sleep(Duration::from_secs(1));
        if let Err(e) = std::env::current_exe().and_then(|exe| Command::new(exe).spawn()) {
            settings::log(&format!("not started again: {e}"));
        }
    }
}

const _: () = assert!(size_of::<usize>() == 8, "library_name reads 64-bit images only");

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsString, fs, path::PathBuf};
    use windows::{
        core::w,
        Win32::{
            Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
            UI::WindowsAndMessaging::*,
        },
    };

    const VICTIM: &str = "KURAMYCH_VICTIM";

    unsafe extern "system" fn broken_window(_: HWND, _: u32, _: WPARAM, _: LPARAM) -> LRESULT {
        std::hint::black_box(8 as *mut u32).write_volatile(1);
        LRESULT(1)
    }

    /// Started by the test below as a separate process. Does nothing in an ordinary run.
    #[test]
    fn victim() {
        let Ok(kind) = std::env::var(VICTIM) else { return };
        listen();
        match kind.as_str() {
            "fault" => unsafe { std::hint::black_box(8 as *mut u32).write_volatile(1) },
            "window" => unsafe {
                let class = WNDCLASSW { lpfnWndProc: Some(broken_window), lpszClassName: w!("Broken"), ..Default::default() };
                RegisterClassW(&class);
                let none = (HWND::default(), HMENU::default(), HINSTANCE::default());
                let _ = CreateWindowExW(WINDOW_EX_STYLE(0), w!("Broken"), w!(""), WS_POPUP, 0, 0, 1, 1, none.0, none.1, none.2, None);
            },
            "guard" => {
                // The guard sees the end of a process that nobody could have caught from inside.
                let mut child = Command::new("cmd").args(["/c", "ping -n 2 127.0.0.1 >nul & exit -1073740791"]).spawn().unwrap();
                assert!(outlive(child.id()));
                child.wait().unwrap();
                assert!(unseen() && history()[0].code == 0xC000_0409);
                seen();
                assert!(!unseen());
                // The same end after a deliberate close is nobody's business.
                closing();
                let mut child = Command::new("cmd").args(["/c", "ping -n 2 127.0.0.1 >nul & exit -1073740791"]).spawn().unwrap();
                assert!(!outlive(child.id()));
                child.wait().unwrap();
                assert!(!unseen() && history().len() == 1);
            }
            _ => panic!("inside `Анна Петрова`"),
        }
    }

    fn sacrifice(kind: &str) -> (Option<i32>, String) {
        let folder: PathBuf = std::env::temp_dir().join(format!("kuramych-test-{}-{kind}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let end = Command::new(std::env::current_exe().unwrap())
            .args(["crash::tests::victim", "--exact"])
            .env(VICTIM, kind)
            .env("APPDATA", OsString::from(&folder))
            .output()
            .unwrap();
        let words = fs::read_to_string(folder.join("Kotik").join(LAST_WORDS)).unwrap_or_default();
        fs::remove_dir_all(&folder).unwrap();
        (end.status.code(), words)
    }

    #[test]
    fn a_dying_process_leaves_the_reason() {
        for kind in ["fault", "window"] {
            let (code, words) = sacrifice(kind);
            assert!(is_crash(code.unwrap() as u32), "{kind}: {code:X?}");
            assert!(words.starts_with("C0000005 kuramych+") && words.contains(" write 8 | "), "{kind}: {words}");
            assert!(words.contains("ntdll.dll+"), "{kind}: {words}");
        }
        let (_, words) = sacrifice("panic");
        assert!(words.starts_with("panic src\\crash.rs:") && words.contains("inside …") && !words.contains("Анна"), "{words}");
    }

    #[test]
    fn the_guard_remembers_the_crash() {
        assert_eq!(sacrifice("guard").0, Some(0));
    }

    #[test]
    fn only_crashes_are_answered() {
        assert!(is_crash(0xC000_0005) && is_crash(0xC000_0409) && is_crash(0xC015_000F) && is_crash(0xC000_041D));
        for code in [0, 1, 0xFFFF_FFFF, 0x4001_0004, 0xC000_013A, 0xC000_0142] {
            assert!(!is_crash(code), "{code:X}");
        }
    }

    #[test]
    fn a_hopeless_start_is_not_repeated() {
        let crash = |at| Crash { at, version: VERSION.into(), lived: 3, code: 0xC000_0005, words: "a\tb".into() };
        assert!(!too_often(&[crash(1000), crash(990)], 1000));
        assert!(too_often(&[crash(1000), crash(990), crash(980)], 1000));
        assert!(!too_often(&[crash(2000), crash(1990), crash(1000)], 2000), "the third one was long ago");
        let kept = parse(&print(&[crash(5), crash(4)]));
        assert_eq!((kept.len(), kept[0].at, kept[0].words.as_str()), (2, 5, "a b"));
        assert!(parse("broken\n\t\t").is_empty());
    }

    #[test]
    fn long_words_are_cut() {
        let mut p = Paper::new();
        write!(p, "{}", "ж".repeat(2000)).unwrap();
        assert_eq!((p.len, std::str::from_utf8(&p.text).is_ok()), (1000, true));
        assert_eq!(without_quotes("byte 1 is inside 'ж' of `Анна ` 5`"), "byte 1 is inside …");
        assert_eq!(without_quotes("no quotes"), "no quotes");
    }
}
