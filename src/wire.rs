//! The language of web.max.ru, read from its own page on 2026-12-27. A frame is ten bytes of header
//! (version 10, kind, number, code, how much it is squeezed, length), then msgpack, usually in an LZ4 block.
use serde_json::{json, Map, Value};

const HEADER: usize = 10;
const LIMIT: usize = 64 << 20;

/// None when the bytes are something else. Never panics: the data comes from the network.
pub fn frame(b: &[u8]) -> Option<Value> {
    if b.len() < HEADER || b[0] != 10 {
        return None;
    }
    let size = u32::from_be_bytes([0, b[7], b[8], b[9]]) as usize;
    let body = b.get(HEADER..HEADER + size).filter(|_| b.len() == HEADER + size)?;
    let payload = match (size, b[6] as usize) {
        (0, _) => Value::Null,
        (_, 0) => msgpack(body)?,
        (_, times) => msgpack(&unsqueeze(body, (size * times).min(LIMIT))?)?,
    };
    Some(json!({ "cmd": b[1], "seq": u16::from_be_bytes([b[2], b[3]]), "opcode": u16::from_be_bytes([b[4], b[5]]), "payload": payload }))
}

/// One LZ4 block without its own header.
fn unsqueeze(b: &[u8], limit: usize) -> Option<Vec<u8>> {
    fn length(r: &mut Reader, short: usize) -> Option<usize> {
        let mut n = short;
        let mut more = short == 15;
        while more {
            let v = r.number(1)? as usize;
            n += v;
            more = v == 255;
        }
        Some(n)
    }
    let mut r = Reader { b, at: 0 };
    let mut out = Vec::new();
    loop {
        let token = r.number(1)? as usize;
        let plain = length(&mut r, token >> 4)?;
        out.extend_from_slice(r.take(plain)?);
        if r.at == b.len() {
            return Some(out);
        }
        let d = r.take(2)?;
        let distance = d[0] as usize | (d[1] as usize) << 8;
        let copy = length(&mut r, token & 15)? + 4;
        let from = out.len().checked_sub(distance).filter(|_| distance > 0)?;
        if out.len() + copy > limit {
            return None;
        }
        (0..copy).for_each(|i| out.push(out[from + i]));
    }
}

fn msgpack(b: &[u8]) -> Option<Value> {
    Reader { b, at: 0 }.value(0)
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let part = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(part)
    }

    fn number(&mut self, bytes: usize) -> Option<u64> {
        Some(self.take(bytes)?.iter().fold(0, |n, b| n << 8 | *b as u64))
    }

    fn text(&mut self, n: usize) -> Option<Value> {
        Some(Value::String(String::from_utf8_lossy(self.take(n)?).into_owned()))
    }

    fn list(&mut self, n: usize, depth: usize) -> Option<Value> {
        (0..n).map(|_| self.value(depth + 1)).collect::<Option<Vec<_>>>().map(Value::Array)
    }

    fn map(&mut self, n: usize, depth: usize) -> Option<Value> {
        let mut map = Map::new();
        for _ in 0..n {
            let key = match self.value(depth + 1)? {
                Value::String(s) => s,
                other => other.to_string(),
            };
            map.insert(key, self.value(depth + 1)?);
        }
        Some(Value::Object(map))
    }

    /// Large numbers travel as an extension of type 1 with a number inside.
    fn extension(&mut self, n: usize) -> Option<Value> {
        let kind = self.take(1)?[0];
        let body = self.take(n)?;
        Some(if kind == 1 { msgpack(body)? } else { json!(format!("extension {kind}")) })
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        if depth > 60 {
            return None;
        }
        let tag = self.take(1)?[0];
        let low = tag as usize;
        Some(match tag {
            0..=0x7F => json!(tag),
            0x80..=0x8F => self.map(low & 15, depth)?,
            0x90..=0x9F => self.list(low & 15, depth)?,
            0xA0..=0xBF => self.text(low & 31)?,
            0xC0 => Value::Null,
            0xC1 => return None,
            0xC2 | 0xC3 => json!(tag == 0xC3),
            0xC4..=0xC6 => {
                let n = self.number(1 << (tag - 0xC4))? as usize;
                self.take(n)?;
                json!("bytes")
            }
            0xC7..=0xC9 => {
                let n = self.number(1 << (tag - 0xC7))? as usize;
                self.extension(n)?
            }
            0xCA => json!(f32::from_bits(self.number(4)? as u32)),
            0xCB => json!(f64::from_bits(self.number(8)?)),
            0xCC..=0xCF => json!(self.number(1 << (tag - 0xCC))?),
            0xD0 => json!(self.number(1)? as u8 as i8),
            0xD1 => json!(self.number(2)? as u16 as i16),
            0xD2 => json!(self.number(4)? as u32 as i32),
            0xD3 => json!(self.number(8)? as i64),
            0xD4..=0xD8 => self.extension(1 << (tag - 0xD4))?,
            0xD9..=0xDB => {
                let n = self.number(1 << (tag - 0xD9))? as usize;
                self.text(n)?
            }
            0xDC | 0xDD => {
                let n = self.number(2 << (tag - 0xDC))? as usize;
                self.list(n, depth)?
            }
            0xDE | 0xDF => {
                let n = self.number(2 << (tag - 0xDE))? as usize;
                self.map(n, depth)?
            }
            0xE0..=0xFF => json!(tag as i8),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::from_base64;

    /// Real frames of a page nobody has signed in to: the first greeting and the wait for the QR code.
    const REAL: &str = include_str!("../assets/max-frames.txt");

    #[test]
    fn real_frames_are_read() {
        let all: Vec<Value> = REAL.lines().map(|l| frame(&from_base64(l)).unwrap()).collect();
        assert!(all.len() >= 5);
        assert_eq!((&all[0]["opcode"], &all[0]["cmd"]), (&json!(6), &json!(0)));
        assert_eq!(all[0]["payload"]["userAgent"]["deviceType"], "WEB");
        assert_eq!(all[1]["payload"]["location"].as_str().map(str::len), Some(2));
        let wait = all.iter().find(|v| v["opcode"] == 289 && v["cmd"] == 1).unwrap();
        assert!(wait["payload"]["status"]["expiresAt"].as_i64().unwrap() > 1_700_000_000_000, "{wait}");
    }

    #[test]
    fn broken_frames_are_refused_quietly() {
        for line in REAL.lines() {
            let good = from_base64(line);
            for cut in 0..good.len() {
                assert!(frame(&good[..cut]).is_none());
            }
            // Any single byte changed: a value or a refusal, but never a crash.
            for i in 0..good.len() {
                for change in [1u8, 0x80, 0xFF] {
                    let mut bad = good.clone();
                    bad[i] ^= change;
                    let _ = frame(&bad);
                }
            }
        }
        assert!(frame(b"{\"a\":1}......").is_none());
    }

    #[test]
    fn plain_and_repeating_bodies() {
        let framed = |times: u8, body: &[u8]| [&[10, 0, 0, 5, 0, 128, times, 0, 0, body.len() as u8], body].concat();
        let ping = framed(0, b"\x81\xABinteractive\xC3");
        assert_eq!(frame(&ping).unwrap()["payload"], json!({"interactive": true}));
        // "aaaaaaaaaaaa" as one letter and a copy that runs into itself.
        let long = framed(9, b"\x23\xACa\x01\x00\x40aaaa");
        assert_eq!(frame(&long).unwrap()["payload"], json!("aaaaaaaaaaaa"));
    }
}
