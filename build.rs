//! Puts the icon, the manifest, the version and the guide into the exe. The toolchain has no resource compiler,
//! so the resource section is written here by hand, as an object file for the linker.
use std::{env, fs, path::PathBuf};

const LANGUAGE: u32 = 1033;
const NAME: &str = "Мистер Курамыч";
const ABOUT: &str = "Мистер Курамыч: сообщения заказчиков без ответа";

/// (type, id, contents)
type Resource = (u32, u32, Vec<u8>);

fn u16s(list: &[u16]) -> Vec<u8> {
    list.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn u32s(list: &[u32]) -> Vec<u8> {
    list.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn text(s: &str) -> Vec<u8> {
    s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

fn align(v: &mut Vec<u8>) {
    while v.len() % 4 != 0 {
        v.push(0);
    }
}

/// An .ico file holds the same pictures as the resources, only the table of contents differs.
fn icons(ico: &[u8]) -> Vec<Resource> {
    let number = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    let mut group = u16s(&[0, 1, count]);
    let mut all = Vec::new();
    for i in 0..count {
        let entry = 6 + i as usize * 16;
        let (size, start) = (number(entry + 8), number(entry + 12));
        group.extend(&ico[entry..entry + 12]);
        group.extend((i + 1).to_le_bytes());
        all.push((3, i as u32 + 1, ico[start..start + size].to_vec()));
    }
    all.push((14, 1, group));
    all
}

/// One block of the version resource: length, value length, kind, key, value, children.
fn block(key: &str, value: &[u8], value_len: usize, is_text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = u16s(&[0, value_len as u16, is_text as u16]);
    b.extend(text(key));
    align(&mut b);
    b.extend(value);
    for c in children {
        align(&mut b);
        b.extend(c);
    }
    let size = b.len() as u16;
    b[..2].copy_from_slice(&size.to_le_bytes());
    b
}

fn version() -> Vec<u8> {
    let part = |name: &str| env::var(name).unwrap().parse::<u32>().unwrap();
    let high = part("CARGO_PKG_VERSION_MAJOR") << 16 | part("CARGO_PKG_VERSION_MINOR");
    let low = part("CARGO_PKG_VERSION_PATCH") << 16;
    let fixed = u32s(&[0xFEEF04BD, 0x10000, high, low, high, low, 0x3F, 0, 0x40004, 1, 0, 0, 0]);
    let number = env::var("CARGO_PKG_VERSION").unwrap();
    let string = |k: &str, v: &str| block(k, &text(v), v.encode_utf16().count() + 1, true, &[]);
    let strings = [
        string("FileDescription", ABOUT),
        string("FileVersion", &number),
        string("OriginalFilename", "kuramych.exe"),
        string("ProductName", NAME),
        string("ProductVersion", &number),
    ];
    let table = block("040904B0", &[], 0, true, &strings);
    let info = block("StringFileInfo", &[], 0, true, &[table]);
    let translation = block("Translation", &u16s(&[LANGUAGE as u16, 1200]), 4, false, &[]);
    block("VS_VERSION_INFO", &fixed, fixed.len(), false, &[info, block("VarFileInfo", &[], 0, true, &[translation])])
}

/// The resource section and the places in it that need the address of the section.
fn section(mut all: Vec<Resource>) -> (Vec<u8>, Vec<u32>) {
    const SUBDIRECTORY: u32 = 1 << 31;
    all.sort_by_key(|r| (r.0, r.1));
    let mut kinds: Vec<u32> = all.iter().map(|r| r.0).collect();
    kinds.dedup();
    let folder = |entries: &[(u32, u32)]| {
        let mut b = u32s(&[0, 0, 0]);
        b.extend(u16s(&[0, entries.len() as u16]));
        entries.iter().for_each(|e| b.extend(u32s(&[e.0, e.1])));
        b
    };
    let size = |entries: usize| 16 + 8 * entries as u32;
    let (names, languages) = (size(kinds.len()), size(kinds.len()) + kinds.len() as u32 * 16 + all.len() as u32 * 8);
    let entries = languages + all.len() as u32 * size(1);
    let data = entries + all.len() as u32 * 16;

    let (mut top, mut middle, mut bottom, mut table, mut contents) = (vec![], vec![], vec![], vec![], vec![]);
    let mut fixes = Vec::new();
    let mut i = 0;
    for kind in kinds {
        top.push((kind, SUBDIRECTORY | (names + middle.len() as u32)));
        let mut ids = Vec::new();
        for (_, id, bytes) in all.iter().filter(|r| r.0 == kind) {
            ids.push((*id, SUBDIRECTORY | (languages + i * size(1))));
            bottom.extend(folder(&[(LANGUAGE, entries + i * 16)]));
            fixes.push(entries + i * 16);
            table.extend(u32s(&[data + contents.len() as u32, bytes.len() as u32, 0, 0]));
            contents.extend(bytes);
            while contents.len() % 8 != 0 {
                contents.push(0);
            }
            i += 1;
        }
        middle.extend(folder(&ids));
    }
    ([folder(&top), middle, bottom, table, contents].concat(), fixes)
}

fn object((raw, fixes): (Vec<u8>, Vec<u32>)) -> Vec<u8> {
    const HEADERS: u32 = 20 + 40;
    let relocations = HEADERS + raw.len() as u32;
    let symbols = relocations + fixes.len() as u32 * 10;
    let mut o = u16s(&[0x8664, 1]);
    o.extend(u32s(&[0, symbols, 1, 0]));
    o.extend(b".rsrc\0\0\0");
    o.extend(u32s(&[0, 0, raw.len() as u32, HEADERS, relocations, 0]));
    o.extend(u16s(&[fixes.len() as u16, 0]));
    o.extend(u32s(&[0x4030_0040])); // initialised data, readable, aligned to 4
    o.extend(raw);
    for place in fixes {
        o.extend(u32s(&[place, 0]));
        o.extend(u16s(&[3])); // address relative to the image
    }
    o.extend(b".rsrc\0\0\0");
    o.extend(u32s(&[0]));
    o.extend(u16s(&[1, 0]));
    o.extend([3, 0]); // static symbol
    o.extend(u32s(&[4])); // empty string table
    o
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for part in data.chunks(3) {
        let n = part.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - part.len()));
        for i in 0..4 {
            out.push(if i <= part.len() { LETTERS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// The guide with its pictures inside, so that it is a single file.
fn guide() -> String {
    let page = fs::read_to_string("docs/guide.html").expect("guide");
    let mut parts = page.split("src=\"img/");
    let mut out = parts.next().unwrap().to_owned();
    for part in parts {
        let (name, rest) = part.split_once('"').unwrap();
        let picture = fs::read(format!("docs/img/{name}")).unwrap_or_else(|e| panic!("docs/img/{name}: {e}"));
        out += &format!("src=\"data:image/png;base64,{}\"{rest}", base64(&picture));
    }
    out
}

fn main() {
    for file in ["build.rs", "assets/kuramych.ico", "assets/kuramych.manifest", "docs/guide.html", "docs/img"] {
        println!("cargo:rerun-if-changed={file}");
    }
    let mut all = icons(&fs::read("assets/kuramych.ico").expect("icon"));
    all.push((16, 1, version()));
    all.push((24, 1, fs::read("assets/kuramych.manifest").expect("manifest")));
    let folder = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(folder.join("guide.html"), guide()).unwrap();
    let file = folder.join("resources.o");
    fs::write(&file, object(section(all))).unwrap();
    println!("cargo:rustc-link-arg={}", file.display());
}
