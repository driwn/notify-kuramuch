//! What the pages receive from their servers, written down without names, texts, keys and ids.
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

/// Words that name the kind of an event, safe to show when they look like identifiers.
const KINDS: [&str; 7] = ["type", "_", "event", "kind", "action", "cmd", "status"];
/// Keys that make a response worth a sample.
const TALK: [&str; 9] = ["last_message", "lastMessage", "messages", "message", "updates", "unread_count", "newMessages", "chats", "conversations"];
const SAMPLE: usize = 2600;
const SAMPLES: usize = 3;

#[derive(Default)]
pub struct Entry {
    pub count: u32,
    pub bytes: usize,
    pub samples: Vec<String>,
}

#[derive(Default)]
pub struct Record {
    /// Ids get short names, the same id always the same one, so that "sender is me" stays visible.
    alias: HashMap<String, usize>,
    pub seen: BTreeMap<String, Entry>,
    pub timeline: Vec<String>,
    /// Own account in MAX, to tell answers from questions.
    pub me: Option<i64>,
    /// The country MAX sees: shows whether a VPN is on.
    pub country: String,
    /// Kinds of chats in MAX: a dialog, a group, a channel.
    chats: HashMap<i64, String>,
    pub incoming: [u32; 2],
    pub outgoing: [u32; 2],
}

/// A message recognised in the data.
#[derive(PartialEq, Debug, Clone, Copy)]
pub enum Talk {
    Incoming,
    Outgoing,
    Unclear,
}

impl Record {
    fn name(&mut self, id: String) -> String {
        let next = self.alias.len() + 1;
        format!("#{}", self.alias.entry(id).or_insert(next))
    }

    fn number(&mut self, n: &serde_json::Number) -> String {
        let Some(v) = n.as_i64() else { return "num".into() };
        match v.abs() {
            0..=9_999 => v.to_string(),
            1_600_000_000..=2_100_000_000 => "time".into(),
            1_600_000_000_000..=2_100_000_000_000 => "time_ms".into(),
            _ => self.name(v.to_string()),
        }
    }

    /// The value with everything private replaced, cut to a readable size.
    fn sample(&mut self, v: &Value, key: &str, depth: usize, out: &mut String) {
        if out.len() > SAMPLE {
            if !out.ends_with('…') {
                out.push('…');
            }
            return;
        }
        match v {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) => {
                let s = self.number(n);
                out.push_str(&s);
            }
            Value::String(s) if s.len() >= 5 && s.bytes().all(|b| b.is_ascii_digit()) => {
                let s = self.name(s.clone());
                out.push_str(&format!("\"{s}\""));
            }
            Value::String(s) if KINDS.contains(&key) && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_') => {
                out.push_str(&format!("\"{s}\""));
            }
            Value::String(s) => out.push_str(&format!("s{}", s.chars().count())),
            _ if depth > 9 => out.push_str("(deep)"),
            Value::Array(a) => {
                out.push('[');
                for (i, x) in a.iter().take(if depth < 5 && a.len() < 12 { 12 } else { 2 }).enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    self.sample(x, "", depth + 1, out);
                }
                out.push_str(&if a.len() > 2 { format!("]x{}", a.len()) } else { "]".into() });
            }
            Value::Object(o) => {
                out.push('{');
                for (i, (k, x)) in o.iter().take(60).enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&mask(k));
                    out.push(':');
                    self.sample(x, k, depth + 1, out);
                }
                out.push('}');
            }
        }
    }

    pub fn note(&mut self, time: &str, line: &str) {
        if self.timeline.len() < 700 {
            self.timeline.push(format!("{time} {line}"));
        }
    }

    /// Something arrived. `place` is the address or the socket. Returns the messages found in it.
    pub fn arrived(&mut self, site: usize, place: &str, live: bool, body: &str) -> (String, Vec<Talk>) {
        self.read(site, place, live, parse(body), body.len())
    }

    /// The same for data that has been read already; `size` is how many bytes it took.
    pub fn read(&mut self, site: usize, place: &str, live: bool, parsed: Option<Value>, size: usize) -> (String, Vec<Talk>) {
        let sign = parsed.as_ref().map(sign).unwrap_or_default();
        let talks = parsed.as_ref().map(|v| self.talks(site, v)).unwrap_or_default();
        let sign = match parsed.as_ref().and_then(|v| self.chat(v)) {
            Some(kind) => format!("{sign}, {kind}"),
            None => sign,
        };
        let name = if sign.is_empty() { place.to_owned() } else { format!("{place} [{sign}]") };
        let keep = parsed.as_ref().is_some_and(|v| live || talkative(v, 0));
        let sample = match &parsed {
            Some(v) if keep && self.seen.get(&name).map_or(0, |e| e.samples.len()) < SAMPLES => {
                let mut s = String::new();
                self.sample(v, "", 0, &mut s);
                Some(s)
            }
            None if live => Some(format!("not JSON, {size} bytes")),
            _ => None,
        };
        if self.seen.len() < 400 || self.seen.contains_key(&name) {
            let e = self.seen.entry(name.clone()).or_default();
            e.count += 1;
            e.bytes += size;
            if let Some(s) = sample.filter(|s| e.samples.len() < SAMPLES && !e.samples.contains(s)) {
                e.samples.push(s);
            }
        }
        for t in &talks {
            match t {
                Talk::Incoming => self.incoming[site] += 1,
                Talk::Outgoing => self.outgoing[site] += 1,
                Talk::Unclear => {}
            }
        }
        (name, talks)
    }

    /// New messages in the formats known so far: long poll of VK, events of MAX.
    fn talks(&mut self, site: usize, v: &Value) -> Vec<Talk> {
        if site == 0 {
            let updates = v["updates"].as_array().or_else(|| v["response"]["updates"].as_array());
            let new = updates.into_iter().flatten().filter(|u| matches!(u[0].as_i64(), Some(4 | 10004)));
            return new.map(|u| u[2].as_i64().map_or(Talk::Unclear, |flags| if flags & 2 != 0 { Talk::Outgoing } else { Talk::Incoming })).collect();
        }
        let payload = &v["payload"];
        if let Some(country) = payload["location"].as_str().filter(|c| c.len() == 2) {
            self.country = country.to_owned();
        }
        for chat in payload["chats"].as_array().into_iter().flatten().chain([&payload["chat"]]) {
            if let (Some(id), Some(kind)) = (chat["id"].as_i64(), chat["type"].as_str()) {
                self.chats.insert(id, kind.chars().filter(char::is_ascii_alphabetic).take(12).collect());
            }
        }
        // Signing in with a saved key, with a code and with a password.
        if !matches!(v["opcode"].as_i64(), Some(18 | 19 | 115 | 128)) {
            return Vec::new();
        }
        if let Some(id) = [&payload["profile"]["contact"]["id"], &payload["profile"]["id"]].into_iter().find_map(Value::as_i64) {
            self.me = Some(id);
        }
        // An edited or removed message comes the same way.
        if v["opcode"] != 128 || v["cmd"] != 0 || !payload["message"]["status"].is_null() {
            return Vec::new();
        }
        match (payload["message"]["sender"].as_i64(), self.me) {
            (Some(_), None) => vec![Talk::Unclear],
            (Some(from), Some(me)) => vec![if from == me { Talk::Outgoing } else { Talk::Incoming }],
            _ => Vec::new(),
        }
    }
}

impl Record {
    fn chat(&self, v: &Value) -> Option<String> {
        let id = (v["opcode"] == 128).then(|| v["payload"]["chatId"].as_i64()).flatten()?;
        let here = v["payload"]["chat"]["type"].as_str().filter(|k| k.bytes().all(|b| b.is_ascii_alphabetic()));
        here.map(str::to_owned).or_else(|| self.chats.get(&id).cloned())
    }
}

/// Some servers put a guard before the JSON.
fn parse(body: &str) -> Option<Value> {
    let start = body.find(['{', '['])?;
    let head = &body[..start];
    if head.chars().count() > 24 {
        return None;
    }
    serde_json::Deserializer::from_str(&body[start..]).into_iter::<Value>().next()?.ok()
}

/// Kinds of events inside, to group what arrives.
fn sign(v: &Value) -> String {
    if let Some(list) = v["updates"].as_array() {
        let mut codes: Vec<String> = list.iter().filter_map(|u| u[0].as_i64()).map(|c| c.to_string()).collect();
        codes.sort();
        codes.dedup();
        return format!("updates {}", if codes.is_empty() { "none".into() } else { codes.join("+") });
    }
    let mut parts = Vec::new();
    for key in ["opcode", "cmd", "type", "event"] {
        match &v[key] {
            Value::Number(n) if n.as_i64().is_some_and(|n| n.abs() < 10_000) => parts.push(format!("{key} {n}")),
            Value::String(s) if s.len() <= 32 && s.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_') => parts.push(format!("{key} {s}")),
            _ => {}
        }
    }
    parts.join(", ")
}

fn talkative(v: &Value, depth: usize) -> bool {
    match v {
        _ if depth > 6 => false,
        Value::Object(o) => o.iter().any(|(k, x)| TALK.contains(&k.as_str()) || talkative(x, depth + 1)),
        Value::Array(a) => a.iter().take(3).any(|x| talkative(x, depth + 1)),
        _ => false,
    }
}

/// Pieces of addresses and names of fields that may be ids, tokens or words of people are hidden
/// whole: a token cut at its dashes would still show parts of itself.
pub fn mask(s: &str) -> String {
    let hide = |piece: &str| {
        let digits = piece.bytes().filter(u8::is_ascii_digit).count();
        if !piece.bytes().all(|b| b.is_ascii_graphic()) || piece.len() > 32 || piece.len() >= 14 && digits > 1 {
            "*".into()
        } else if digits >= 5 {
            piece.chars().take_while(char::is_ascii_alphabetic).take(12).chain(['*']).collect()
        } else {
            piece.to_owned()
        }
    };
    s.split('/').map(hide).collect::<Vec<String>>().join("/")
}

/// Host and path of an address, never the query: keys are passed there.
pub fn place(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    mask(rest.split(['?', '#']).next().unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_private_is_kept() {
        let mut r = Record::default();
        let body = r#"{"response":{"items":[{"last_message":{"from_id":123456789,"out":0,"text":"Привет, Анна","date":1798299957}}],
            "access_token":"vk1.a.SECRET","phone":"79991234567","vk1.a.SECRETKEY-SECRETKEY-SECRETKEY-SECRET":1,"type":"Анна","Иван":2}}"#;
        let (name, _) = r.arrived(0, &place("https://api.vk.com/method/messages.getConversations?access_token=SECRET"), false, body);
        assert_eq!(name, "api.vk.com/method/messages.getConversations");
        let all = format!("{:?}", r.seen.values().flat_map(|e| &e.samples).collect::<Vec<_>>());
        for private in ["123456789", "Анна", "Привет", "SECRET", "7999", "Иван", "1798299957"] {
            assert!(!all.contains(private) && !name.contains(private), "{private} is in {all}");
        }
        assert!(all.contains("out:0") && all.contains("last_message") && all.contains("time"), "{all}");
    }

    #[test]
    fn addresses_lose_ids_and_queries() {
        assert_eq!(place("https://im.vk.com/nim123456789?key=SECRET&ts=1"), "im.vk.com/nim*");
        assert_eq!(place("wss://ws-api.example.ru/websocket"), "ws-api.example.ru/websocket");
        assert_eq!(place("https://a.ru/x/vk1.a.Qw3-Er5_Ty/y"), "a.ru/x/*/y");
        assert_eq!(place("https://a.ru/x/eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9abc/y"), "a.ru/x/*/y");
    }

    #[test]
    fn the_same_id_keeps_its_name() {
        let mut r = Record::default();
        let mut s = String::new();
        r.sample(&serde_json::json!([777_777, 888_888, "777777"]), "", 0, &mut s);
        assert_eq!(s, "[#1,#2,\"#1\"]x3");
    }

    #[test]
    fn questions_and_answers_are_told_apart() {
        let mut r = Record::default();
        let vk = r#"{"ts":1,"updates":[[10004,5,0,1,222222222,1798299957,"Привет"],[10004,6,2,1,222222222,1798299957,"Да"],[63,1]]}"#;
        assert_eq!(r.arrived(0, "im.vk.com", true, vk).1, [Talk::Incoming, Talk::Outgoing]);
        let event = r#"{"ver":11,"cmd":0,"opcode":128,"payload":{"chatId":1,"message":{"sender":555555,"text":"Привет"}}}"#;
        assert_eq!(r.arrived(1, "ws", true, event).1, [Talk::Unclear], "own account is not known yet");
        r.arrived(1, "ws", true, r#"{"opcode":19,"payload":{"profile":{"contact":{"id":555555}},"chats":[{"id":1,"type":"DIALOG"}]}}"#);
        assert_eq!(r.arrived(1, "ws", true, event).1, [Talk::Outgoing]);
        assert_eq!((r.incoming, r.outgoing), ([1, 0], [1, 1]));
        let (name, _) = r.arrived(1, "ws", true, event);
        assert_eq!(name, "ws [opcode 128, cmd 0, DIALOG]");
        let edited = event.replace("\"text\"", "\"status\":\"EDITED\",\"text\"");
        assert!(r.arrived(1, "ws", true, &edited).1.is_empty(), "nobody has written anything new");
        r.arrived(1, "ws", true, r#"{"opcode":32,"payload":{"profile":{"contact":{"id":777777}}}}"#);
        assert_eq!(r.me, Some(555555), "a profile of somebody else");
    }

    #[test]
    fn guards_before_json_and_plain_text_are_fine() {
        assert!(parse("for (;;);{\"a\":1}").is_some() && parse("<!-- {\"a\":1}").is_some());
        assert!(parse("ok").is_none() && parse("<html>{").is_none());
    }
}
