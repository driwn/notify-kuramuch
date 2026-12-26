//! Dates and mail header decoding.
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    Globalization::{MultiByteToWideChar, MULTI_BYTE_TO_WIDE_CHAR_FLAGS},
    Storage::FileSystem::FileTimeToLocalFileTime,
    System::Time::FileTimeToSystemTime,
};

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

pub fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// The moment on this process's clock that matches a unix time. The future counts as now.
pub fn instant_of(unix: i64) -> Instant {
    let now = Instant::now();
    now.checked_sub(Duration::from_secs((unix_now() - unix).max(0) as u64)).unwrap_or(now)
}

/// "26.12.2026 19:45:57" by the clock of this computer.
pub fn local_time(unix: i64) -> String {
    let steps = (unix + 11_644_473_600) as u64 * 10_000_000;
    let utc = FILETIME { dwLowDateTime: steps as u32, dwHighDateTime: (steps >> 32) as u32 };
    let (mut local, mut t) = (FILETIME::default(), SYSTEMTIME::default());
    let _ = unsafe { FileTimeToLocalFileTime(&utc, &mut local).and_then(|_| FileTimeToSystemTime(&local, &mut t)) };
    format!("{:02}.{:02}.{} {:02}:{:02}:{:02}", t.wDay, t.wMonth, t.wYear, t.wHour, t.wMinute, t.wSecond)
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// "26-Dec-2026 17:39:01 +0300" to unix time.
pub fn parse_imap_date(s: &str) -> Option<i64> {
    let mut parts = s.split_whitespace();
    let (date, time, zone) = (parts.next()?, parts.next()?, parts.next()?);
    let mut d = date.split('-');
    let day: i64 = d.next()?.parse().ok()?;
    let name = d.next()?;
    let month = MONTHS.iter().position(|m| m.eq_ignore_ascii_case(name))? as i64 + 1;
    let year: i64 = d.next()?.parse().ok()?;
    let mut t = time.split(':').map(|v| v.parse::<i64>().ok());
    let clock = t.next()?? * 3600 + t.next()?? * 60 + t.next()??;
    let hhmm: i64 = zone.get(1..)?.parse().ok()?;
    let shift = (hhmm / 100 * 3600 + hhmm % 100 * 60) * if zone.starts_with('-') { -1 } else { 1 };
    Some(days(year, month, day) * 86_400 + clock - shift)
}

/// Unix time to the "26-Dec-2026" form used by IMAP SEARCH.
pub fn imap_day(unix: i64) -> String {
    let z = unix.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + (month <= 2) as i64;
    format!("{}-{}-{year}", doy - (153 * mp + 2) / 5 + 1, MONTHS[month as usize - 1])
}

pub fn from_base64(s: &str) -> Vec<u8> {
    let (mut out, mut acc, mut bits) = (Vec::new(), 0u32, 0);
    for b in s.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

fn from_q(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let hex = (b[i] == b'=').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        match (hex, b[i]) {
            (Some(v), _) => {
                out.push(v);
                i += 2;
            }
            (_, b'_') => out.push(b' '),
            (_, c) => out.push(c),
        }
        i += 1;
    }
    out
}

fn decode_bytes(charset: &str, bytes: &[u8]) -> String {
    let page = match charset.to_ascii_lowercase().as_str() {
        "windows-1251" | "cp1251" => 1251,
        "koi8-r" => 20866,
        "koi8-u" => 21866,
        "iso-8859-5" => 28595,
        "iso-8859-1" | "windows-1252" => 1252,
        "cp866" | "ibm866" => 866,
        _ => return String::from_utf8_lossy(bytes).into_owned(),
    };
    unsafe {
        let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
        let mut wide = vec![0u16; MultiByteToWideChar(page, flags, bytes, None).max(0) as usize];
        let n = MultiByteToWideChar(page, flags, bytes, Some(&mut wide)).max(0) as usize;
        String::from_utf16_lossy(&wide[..n])
    }
}

/// Decodes "=?utf-8?B?...?=" words. Neighbours in one charset are joined first: letters may be split between them.
pub fn decode_header(raw: &str) -> String {
    let mut out = String::new();
    let mut held: Option<(String, Vec<u8>)> = None;
    let mut rest = raw;
    while let Some(start) = rest.find("=?") {
        let word = (|| {
            let mut p = rest[start + 2..].splitn(3, '?');
            let (charset, kind, tail) = (p.next()?, p.next()?, p.next()?);
            let end = tail.find("?=")?;
            let bytes = match kind {
                "B" | "b" => from_base64(&tail[..end]),
                "Q" | "q" => from_q(&tail[..end]),
                _ => return None,
            };
            Some((charset.split('*').next()?.to_ascii_lowercase(), bytes, &tail[end + 2..]))
        })();
        let Some((charset, bytes, tail)) = word else { break };
        let before = &rest[..start];
        match &mut held {
            Some((c, b)) if before.trim().is_empty() && *c == charset => b.extend(bytes),
            _ => {
                let glue = held.is_some() && before.trim().is_empty();
                if let Some((c, b)) = held.take() {
                    out += &decode_bytes(&c, &b);
                }
                if !glue {
                    out += before;
                }
                held = Some((charset, bytes));
            }
        }
        rest = tail;
    }
    if let Some((c, b)) = held {
        out += &decode_bytes(&c, &b);
    }
    out + rest
}

/// Header lines as (lower case name, decoded value), folded lines joined.
pub fn headers(raw: &[u8]) -> Vec<(String, String)> {
    let text = std::str::from_utf8(raw).map(str::to_owned).unwrap_or_else(|_| decode_bytes("windows-1251", raw));
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        match lines.last_mut() {
            Some(last) if line.starts_with([' ', '\t']) => {
                last.push(' ');
                last.push_str(line.trim());
            }
            _ => lines.push(line.to_owned()),
        }
    }
    lines.iter().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned())).collect()
}

/// Splits `"Name" <user@host>` into a readable name and a lower case address.
pub fn person(raw: &str) -> (String, String) {
    let (name, address) = match (raw.rfind('<'), raw.rfind('>')) {
        (Some(a), Some(b)) if a < b => (&raw[..a], &raw[a + 1..b]),
        _ => ("", raw),
    };
    let address = address.trim().to_lowercase();
    let name = decode_header(name.trim().trim_matches('"')).replace("\\\"", "\"");
    (if name.trim().is_empty() { address.clone() } else { name.trim().to_owned() }, address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_both_ways() {
        assert_eq!(parse_imap_date("01-Jan-1970 03:00:00 +0300"), Some(0));
        assert_eq!(parse_imap_date("26-Dec-2026 17:39:01 +0300"), Some(1_798_295_941));
        assert_eq!(parse_imap_date(" 5-Feb-2027 00:00:00 -0130"), Some(1_801_791_000));
        assert_eq!(parse_imap_date("nonsense"), None);
        assert_eq!(imap_day(1_798_295_941), "26-Dec-2026");
        assert_eq!(imap_day(951_782_400), "29-Feb-2000");
        for n in 0..4000 {
            let day = n * 86_400 * 9;
            assert_eq!(parse_imap_date(&format!("{} 00:00:00 +0000", imap_day(day))), Some(day));
        }
    }

    #[test]
    fn russian_headers() {
        assert_eq!(decode_header("=?UTF-8?B?0J/RgNC40LLQtdGC?="), "Привет");
        assert_eq!(decode_header("=?koi8-r?Q?=F0=D2=C9=D7=C5=D4?= 5"), "Привет 5");
        assert_eq!(decode_header("Re: =?windows-1251?B?z/Do4uXy?="), "Re: Привет");
        // One letter split between two words.
        assert_eq!(decode_header("=?utf-8?B?0J8=?= =?utf-8?B?0Q==?= =?utf-8?B?gA==?="), "Пр");
        assert_eq!(decode_header("=?broken"), "=?broken");
        assert_eq!(decode_header("=?utf-8?Q?a=?="), "a=");
    }

    #[test]
    fn people() {
        assert_eq!(person("\"=?UTF-8?B?0JDQvdC90LA=?=\" <Anna@Mail.ru>"), ("Анна".into(), "anna@mail.ru".into()));
        assert_eq!(person("anna@mail.ru"), ("anna@mail.ru".into(), "anna@mail.ru".into()));
        assert_eq!(person("<a@b.ru>"), ("a@b.ru".into(), "a@b.ru".into()));
        assert_eq!(person(""), (String::new(), String::new()));
    }

    #[test]
    fn folded_lines_are_joined() {
        let h = headers(b"Subject: one\r\n two\r\nFrom: a@b.ru\r\n\r\n");
        assert_eq!(h, [("subject".into(), "one two".into()), ("from".into(), "a@b.ru".into())]);
    }
}
