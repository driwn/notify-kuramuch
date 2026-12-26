//! Personal chats of VK and MAX that wait for an answer, found in what their pages receive from the
//! servers. No Windows calls here. The same message may come several times and in any order.
use crate::{
    community,
    inbox::{Card, Key, Source},
    text::instant_of,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

/// Closed and forgotten chats are not kept longer, and older messages do not become cards.
const KEPT: i64 = 30 * 86400;
/// The first page of chats comes in parts; within this time they all count as old.
const FIRST: i64 = 60;
/// A list this long with nothing familiar in it: more people may be waiting below its end.
const LONG: usize = 15;
/// Not a chat but a request to look with one's own eyes.
pub const REMINDER: i64 = 0;
/// VK itself writes from here: login codes and news.
const VK_SERVICE: i64 = 100;
/// Group chats of VK start here.
const VK_GROUPS: i64 = 2_000_000_000;

/// What a piece of data says about the page.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sign {
    /// Nothing about messages.
    Nothing,
    /// The connection lives, if somebody has signed in.
    Alive,
    /// Messages of the account come here.
    SignedIn,
    /// The page asks to sign in.
    SignedOut,
}

#[derive(Clone, PartialEq, Debug, Default)]
struct Chat {
    /// Whose name to look for.
    person: i64,
    name: String,
    text: String,
    /// Growing marks of the last question, the last answer and the question closed by an employee.
    asked: i64,
    answered: i64,
    closed: i64,
    /// When the first unanswered message came.
    since: i64,
}

impl Chat {
    fn waits(&self) -> bool {
        self.asked > self.answered.max(self.closed)
    }
}

struct Message {
    chat: i64,
    person: i64,
    /// Grows from message to message within the chat.
    mark: i64,
    time: i64,
    own: bool,
    text: String,
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Chats {
    /// Own account in MAX.
    me: Option<i64>,
    /// The newest message at the time of the connection: older ones are not shown. None before it.
    since: Option<i64>,
    /// The newest message seen so far.
    latest: i64,
    /// Until when the first lists come.
    first: i64,
    chats: BTreeMap<i64, Chat>,
    people: HashMap<i64, String>,
    /// Something on the cards has changed.
    pub changed: bool,
}

impl Chats {
    pub fn print(&self, now: i64) -> String {
        let worth = |c: &Chat| c.waits() || c.closed > c.answered && c.since > now - KEPT;
        let chats: Vec<Value> = self
            .chats
            .iter()
            .filter(|(_, c)| worth(c))
            .map(|(id, c)| json!([id, c.person, c.name, c.text, c.asked, c.answered, c.closed, c.since]))
            .collect();
        json!({ "me": self.me, "since": self.since, "latest": self.latest, "chats": chats }).to_string()
    }

    pub fn parse(text: &str) -> Self {
        let v: Value = serde_json::from_str(text).unwrap_or_default();
        let (number, word) = (|v: &Value| v.as_i64().unwrap_or(0), |v: &Value| v.as_str().unwrap_or("").to_owned());
        let chat = |c: &Value| Chat {
            person: number(&c[1]),
            name: word(&c[2]),
            text: word(&c[3]),
            asked: number(&c[4]),
            answered: number(&c[5]),
            closed: number(&c[6]),
            since: number(&c[7]),
        };
        Self {
            me: v["me"].as_i64(),
            since: v["since"].as_i64(),
            latest: number(&v["latest"]),
            chats: v["chats"].as_array().into_iter().flatten().map(|c| (number(&c[0]), chat(c))).collect(),
            ..Default::default()
        }
    }

    pub fn cards(&self, source: Source) -> Vec<Card> {
        let nameless = if source == Source::Max { "Заказчик из MAX" } else { "Заказчик из VK" };
        self.chats
            .iter()
            .filter(|(_, c)| c.waits())
            .map(|(id, c)| Card {
                key: Key { source, id: *id as u64 },
                version: c.asked as u64,
                title: if c.name.is_empty() { nameless.into() } else { c.name.clone() },
                body: c.text.clone(),
                at: instant_of(c.since),
                url: String::new(),
                by_hand: *id == REMINDER,
            })
            .collect()
    }

    /// An employee has closed the card.
    pub fn close(&mut self, id: i64) {
        if let Some(c) = self.chats.get_mut(&id) {
            c.closed = c.asked;
            self.changed = true;
        }
    }

    fn take(&mut self, m: Message) {
        self.latest = self.latest.max(m.time);
        let name = self.people.get(&m.person).cloned();
        let c = self.chats.entry(m.chat).or_default();
        let before = c.waits();
        if m.own {
            c.answered = c.answered.max(m.mark);
            self.changed |= before != c.waits();
        } else if m.mark > c.asked {
            if !before {
                c.since = m.time;
            }
            (c.asked, c.person, c.text) = (m.mark, m.person, m.text);
            c.name = name.unwrap_or_else(|| std::mem::take(&mut c.name));
            self.changed = true;
        }
    }

    /// The first sign of life after the connection.
    fn settle(&mut self, now: i64) {
        if self.since.is_none() {
            (self.since, self.first) = (Some(self.latest), now + FIRST);
        }
    }

    /// The last messages of many chats, as the page gets them after it is opened. The flag marks
    /// chats that stand at the top whatever their age is.
    fn take_list(&mut self, list: Vec<(Message, bool)>, now: i64) {
        let Some(newest) = list.iter().map(|(m, _)| m.time).max() else { return };
        self.settle(now);
        if now < self.first {
            self.since = Some(self.since.unwrap_or(0).max(newest));
        }
        let since = self.since.unwrap_or(0);
        let oldest = list.iter().filter(|(_, pinned)| !pinned).map(|(m, _)| m.time).min();
        if now >= self.first && list.len() >= LONG && oldest.is_some_and(|t| t > self.latest.max(since)) {
            let text = "Пока меня не было, написали многие. Я вижу не всех".into();
            let c = Chat { name: "Посмотрите чаты сами".into(), text, asked: newest, since: newest, ..Default::default() };
            self.chats.insert(REMINDER, c);
            self.changed = true;
        }
        for (m, _) in list {
            if m.own || m.time > since.max(now - KEPT) {
                self.take(m);
            }
        }
    }

    fn meet(&mut self, id: i64, name: String) {
        if name.is_empty() || self.people.get(&id) == Some(&name) {
            return;
        }
        if self.people.len() > 5000 {
            self.people.clear();
        }
        for c in self.chats.values_mut().filter(|c| c.person == id && c.name != name) {
            c.name = name.clone();
            self.changed |= c.waits();
        }
        self.people.insert(id, name);
    }

    /// An answer of a VK server.
    pub fn vk(&mut self, v: &Value, now: i64) -> Sign {
        let Some(updates) = v["updates"].as_array().filter(|_| !v["ts"].is_null()) else {
            self.search(v, 0, now);
            return Sign::Nothing;
        };
        // [code, number in the chat, flags, _, chat, time, text, _, attachments, …]
        for u in updates.iter().filter(|u| matches!(u[0].as_i64(), Some(4 | 10004))) {
            let (Some(mark), Some(flags), Some(chat)) = (u[1].as_i64(), u[2].as_i64(), u[4].as_i64()) else { continue };
            if vk_person(chat) {
                let time = u[5].as_i64().unwrap_or(now);
                self.take(Message { chat, person: chat, mark, time, own: flags & 2 != 0, text: vk_text(&u[6], &u[8]) });
            }
        }
        self.settle(now);
        Sign::SignedIn
    }

    /// Conversations and names may be anywhere inside an answer.
    fn search(&mut self, v: &Value, depth: usize, now: i64) {
        match v {
            _ if depth > 12 => {}
            Value::Array(list) => {
                self.take_list(list.iter().flat_map(vk_conversation).collect(), now);
                list.iter().for_each(|x| self.search(x, depth + 1, now));
            }
            Value::Object(o) => {
                if let (Some(id), Some(first)) = (v["id"].as_i64(), v["first_name"].as_str()) {
                    self.meet(id, format!("{first} {}", v["last_name"].as_str().unwrap_or("")).trim().to_owned());
                }
                o.values().for_each(|x| self.search(x, depth + 1, now));
            }
            _ => {}
        }
    }

    /// A frame that MAX has received, already unpacked.
    pub fn max(&mut self, v: &Value, now: i64) -> Sign {
        const PING: i64 = 1;
        const LOGIN: [i64; 3] = [18, 19, 115];
        const SEND: i64 = 64;
        const PUSH: i64 = 128;
        const QR: i64 = 288;
        let (Some(code), Some(kind), p) = (v["opcode"].as_i64(), v["cmd"].as_i64(), &v["payload"]) else { return Sign::Nothing };
        let login = LOGIN.contains(&code);
        if code == QR || kind == 3 && login {
            return Sign::SignedOut;
        }
        let me = if login { p["profile"]["contact"]["id"].as_i64() } else { None };
        if me.is_some() && me != self.me {
            if self.me.is_some() {
                // Somebody else's chats now.
                *self = Self { changed: true, ..Default::default() };
            }
            self.me = me;
        }
        for c in p["contacts"].as_array().into_iter().flatten() {
            let name = c["names"][0]["name"].as_str().map(str::to_owned);
            let name = name.or_else(|| c["names"][0]["firstName"].as_str().map(str::to_owned));
            if let (Some(id), Some(name)) = (c["id"].as_i64(), name) {
                self.meet(id, name.trim().to_owned());
            }
        }
        let list = p["chats"].as_array().into_iter().flatten();
        let list = list.filter_map(|c| Some((max_message(c["id"].as_i64().filter(|_| max_person(c))?, &c["lastMessage"], self.me)?, false)));
        self.take_list(list.collect(), now);
        // New messages, and the answers sent from this page.
        if (code, kind) == (PUSH, 0) || (code, kind) == (SEND, 1) {
            // Groups and channels have negative numbers.
            let chat = p["chatId"].as_i64().filter(|id| *id > 0 && (p["chat"].is_null() || max_person(&p["chat"])));
            if let Some(m) = chat.and_then(|id| max_message(id, &p["message"], self.me)) {
                self.take(m);
            }
        }
        match me {
            Some(_) => {
                self.settle(now);
                Sign::SignedIn
            }
            // Nobody gets these without an account, even if the greeting was missed.
            None if (code, kind) == (PUSH, 0) || p["chats"].is_array() => Sign::SignedIn,
            None if code == PING || kind == 0 || kind == 1 => Sign::Alive,
            None => Sign::Nothing,
        }
    }
}

fn vk_person(id: i64) -> bool {
    id > 0 && id < VK_GROUPS && id != VK_SERVICE
}

/// An element of a list of conversations: its last message, sometimes a few.
fn vk_conversation(v: &Value) -> Vec<(Message, bool)> {
    let talk = &v["conversation"];
    let Some(chat) = talk["peer"]["id"].as_i64().filter(|id| vk_person(*id)) else { return Vec::new() };
    let pinned = talk["sort_id"]["major_id"].as_i64().unwrap_or(0) > 0;
    let messages = [&v["last_message"], &v["message"]].into_iter().flat_map(|m| match m {
        Value::Array(list) => list.iter().collect(),
        Value::Object(_) => vec![m],
        _ => Vec::new(),
    });
    let read = |m: &Value| {
        let mark = m["conversation_message_id"].as_i64().or(m["cmid"].as_i64())?;
        let own = m["out"].as_i64()? == 1;
        Some((Message { chat, person: chat, mark, time: m["date"].as_i64()?, own, text: community::describe(m) }, pinned))
    };
    messages.filter_map(read).collect()
}

/// Text of a pushed message: with HTML in it, and attachments as "attach1_type".
fn vk_text(text: &Value, files: &Value) -> String {
    let mut t = text.as_str().unwrap_or("").replace("<br>", " ").replace('\n', " ");
    for (code, letter) in [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&amp;", "&")] {
        t = t.replace(code, letter);
    }
    let kinds = (1..=10).map_while(|i| files[format!("attach{i}_type")].as_str());
    let list: Vec<Value> = kinds.map(|k| json!({ "type": k })).collect();
    community::describe(&json!({ "text": t, "attachments": list }))
}

/// Not a group, not a bot, not MAX itself with its login codes.
fn max_person(c: &Value) -> bool {
    c["type"] == "DIALOG" && c["options"]["SERVICE_CHAT"] != true && c["hasBots"] != true && (c["status"].is_null() || c["status"] == "ACTIVE")
}

fn max_message(chat: i64, m: &Value, me: Option<i64>) -> Option<Message> {
    let (from, time) = (m["sender"].as_i64()?, m["time"].as_i64()?);
    let files = m["attaches"].as_array().map(Vec::as_slice).unwrap_or_default();
    // "Anna has joined MAX" is not a question. A removed message is not one either.
    if chat == REMINDER || files.iter().any(|f| f["_type"] == "CONTROL") || m["status"] == "REMOVED" {
        return None;
    }
    let file = files.iter().find_map(|f| {
        Some(match f["_type"].as_str()? {
            "FILE" => format!("📎 {}", f["name"].as_str().unwrap_or("Файл")),
            "PHOTO" => "📷 Фото".into(),
            "VIDEO" => "🎬 Видео".into(),
            "AUDIO" => "🎤 Голосовое сообщение".into(),
            "STICKER" => "Стикер".into(),
            "CONTACT" => "👤 Контакт".into(),
            "LOCATION" => "📍 Место на карте".into(),
            "CALL" => "📞 Звонок".into(),
            "INLINE_KEYBOARD" => return None,
            _ => "📎 Вложение".into(),
        })
    });
    let text = m["text"].as_str().unwrap_or("").replace('\n', " ");
    let text = match (text.trim(), file) {
        ("", None) => "Новое сообщение".into(),
        ("", Some(f)) => f,
        (t, None) => t.to_owned(),
        (t, Some(f)) => format!("{t} {f}"),
    };
    Some(Message { chat, person: from, mark: time, time: time / 1000, own: me == Some(from), text })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_798_300_000;
    const ANNA: i64 = 222_222;
    const ME: i64 = 555_555;

    fn poll(list: Value) -> Value {
        json!({ "ts": 82, "pts": 1, "updates": list })
    }
    fn push(cmid: i64, own: bool, chat: i64, text: &str) -> Value {
        json!([10004, cmid, if own { 2 | 1 } else { 1 }, 7, chat, NOW + cmid, text, {}, {}, 0, 99, 0])
    }
    fn talk(chat: i64, cmid: i64, own: bool, time: i64) -> Value {
        json!({
            "conversation": { "peer": { "id": chat, "type": "user" }, "sort_id": { "major_id": 0 } },
            "message": [{ "date": time, "from_id": 1, "out": own as u8, "conversation_message_id": cmid, "text": "Текст", "attachments": [], "peer_id": chat }]
        })
    }
    fn page(list: Vec<Value>) -> Value {
        json!({ "response": [{ "conversations_info": list, "server_version": 1 }, null] })
    }
    fn names(c: &Chats, s: Source) -> Vec<(String, String)> {
        c.cards(s).into_iter().map(|c| (c.title, c.body)).collect()
    }
    fn vk(list: &[Value]) -> Chats {
        let mut c = Chats::default();
        c.vk(&page(vec![talk(9, 1, false, NOW - 500)]), NOW - 400);
        list.iter().for_each(|v| {
            c.vk(v, NOW);
        });
        c
    }

    #[test]
    fn vk_customer_waits_until_the_answer() {
        let mut c = vk(&[]);
        assert_eq!(c.vk(&poll(json!([])), NOW), Sign::SignedIn, "an empty answer also means that messages come");
        assert_eq!(c.vk(&json!({ "failed": 2 }), NOW), Sign::Nothing);
        c.vk(&poll(json!([push(5, false, ANNA, "Сколько стоит<br>&quot;А4&quot;?"), push(6, false, ANNA, "Ау"), [63, ANNA, [ANNA], 1, NOW]])), NOW);
        assert_eq!(names(&c, Source::Personal), [("Заказчик из VK".into(), "Ау".into())]);
        assert_eq!((c.chats[&ANNA].since, c.cards(Source::Personal)[0].version), (NOW + 5, 6), "waits since the first message");
        c.changed = false;
        c.vk(&json!({ "response": [{ "id": ANNA, "first_name": "Анна", "last_name": "Петрова" }] }), NOW);
        assert!(c.changed && names(&c, Source::Personal)[0].0 == "Анна Петрова", "the name comes later");
        c.vk(&poll(json!([push(7, true, ANNA, "10 рублей")])), NOW);
        assert!(c.cards(Source::Personal).is_empty());
        c.vk(&poll(json!([push(8, false, ANNA, "Спасибо")])), NOW);
        assert_eq!(c.chats[&ANNA].since, NOW + 8);
    }

    #[test]
    fn order_and_repeats_do_not_matter() {
        let (ask, answer) = (poll(json!([push(5, false, ANNA, "?")])), poll(json!([push(6, true, ANNA, "!")])));
        assert!(vk(&[ask.clone(), answer.clone()]).cards(Source::Personal).is_empty());
        assert!(vk(&[answer.clone(), ask.clone(), ask.clone()]).cards(Source::Personal).is_empty(), "the question is older than the answer");
        assert_eq!(vk(&[answer, poll(json!([push(7, false, ANNA, "?")])), ask]).cards(Source::Personal).len(), 1);
    }

    #[test]
    fn groups_communities_and_vk_itself_are_not_customers() {
        let all = [VK_GROUPS + 1, -5, VK_SERVICE].map(|id| push(5, false, id, "Код 1234"));
        assert!(vk(&[poll(json!(all))]).cards(Source::Personal).is_empty());
        let list = [VK_GROUPS + 1, -5, VK_SERVICE].map(|id| talk(id, 5, false, NOW));
        assert!(vk(&[page(list.to_vec())]).cards(Source::Personal).is_empty());
    }

    #[test]
    fn old_chats_are_not_shown_but_missed_messages_are() {
        let mut c = Chats::default();
        c.vk(&page(vec![talk(1, 5, false, NOW - 900), talk(2, 5, true, NOW - 800)]), NOW);
        c.vk(&page(vec![talk(3, 5, false, NOW - 700)]), NOW + 5);
        assert!(c.cards(Source::Personal).is_empty(), "everything before the connection is old");
        c.vk(&poll(json!([push(5, false, ANNA, "?")])), NOW + 6);

        let mut c = Chats::parse(&c.print(NOW));
        assert_eq!(c.cards(Source::Personal).len(), 1, "the next morning the card is still here");
        let later = NOW + 50_000;
        c.vk(&page(vec![talk(4, 1, false, later - 9), talk(ANNA, 7, true, later - 10), talk(1, 5, false, NOW - 900)]), later);
        assert_eq!(c.cards(Source::Personal).iter().map(|c| c.key.id).collect::<Vec<_>>(), [4], "Anna got her answer from a phone");
    }

    #[test]
    fn a_wrong_clock_loses_nobody() {
        let mut c = Chats::default();
        c.vk(&page(vec![talk(1, 5, false, NOW)]), NOW + 40_000);
        c.vk(&poll(json!([push(6, false, ANNA, "?")])), NOW + 40_010);
        assert_eq!(c.cards(Source::Personal).len(), 1, "the clock of this computer is ahead of the server");
    }

    #[test]
    fn closed_card_stays_closed_until_the_customer_writes_again() {
        let mut c = vk(&[poll(json!([push(5, false, ANNA, "?")]))]);
        c.close(ANNA);
        assert!(c.cards(Source::Personal).is_empty());
        let mut c = Chats::parse(&c.print(NOW));
        let morning = NOW + 40_000;
        c.vk(&page(vec![talk(ANNA, 5, false, NOW + 5)]), morning);
        assert!(c.cards(Source::Personal).is_empty(), "also after a restart");
        c.vk(&poll(json!([push(6, false, ANNA, "?")])), morning);
        assert_eq!(c.cards(Source::Personal).len(), 1);
        assert!(!Chats::parse(&c.print(NOW)).chats.is_empty());
        c.close(ANNA);
        assert!(Chats::parse(&c.print(NOW + 2 * KEPT)).chats.is_empty(), "the file does not grow for years");
    }

    #[test]
    fn a_long_list_of_new_chats_asks_to_look() {
        let mut c = vk(&[]);
        let later = NOW + 90_000;
        let list = |from: i64| page((0..20).map(|i| talk(1000 + i, 1, i % 2 == 0, from + i)).collect());
        c.vk(&list(later - 100), later);
        let cards = c.cards(Source::Personal);
        assert_eq!(cards.len(), 11);
        assert!(cards[0].by_hand && cards[0].title.contains("сами"));
        c.close(REMINDER);
        c.vk(&list(later - 100), later);
        assert_eq!(c.cards(Source::Personal).len(), 10, "nothing new, no second request");
    }

    #[test]
    fn attachments_are_named() {
        assert_eq!(vk_text(&json!(""), &json!({ "attach1_type": "photo", "attach1": "1_2" })), "📷 Фото");
        assert_eq!(vk_text(&json!(""), &json!([])), "Новое сообщение");
        let m = |v: Value| max_message(1, &v, None).map(|m| m.text);
        assert_eq!(
            m(json!({ "sender": 1, "time": 1, "text": "Вот", "attaches": [{ "_type": "FILE", "name": "диплом.pdf" }] })).unwrap(),
            "Вот 📎 диплом.pdf"
        );
        assert_eq!(m(json!({ "sender": 1, "time": 1, "text": "", "attaches": [{ "_type": "CONTROL", "event": "joined" }] })), None);
    }

    fn frame(code: i64, kind: i64, payload: Value) -> Value {
        json!({ "cmd": kind, "seq": 1, "opcode": code, "payload": payload })
    }
    fn max_text(from: i64, time: i64) -> Value {
        json!({ "id": time * 65536, "time": time * 1000, "type": "USER", "sender": from, "text": "Привет", "attaches": [] })
    }
    fn dialog(id: i64, from: i64, time: i64) -> Value {
        json!({ "id": id, "type": "DIALOG", "status": "ACTIVE", "lastMessage": max_text(from, time) })
    }
    fn login(me: i64, chats: Vec<Value>) -> Value {
        frame(19, 1, json!({ "profile": { "contact": { "id": me } }, "chats": chats, "contacts": [] }))
    }

    #[test]
    fn max_customer_waits_until_the_answer() {
        let mut c = Chats::default();
        assert_eq!(c.max(&frame(6, 1, json!({ "location": "RU" })), NOW), Sign::Alive);
        assert_eq!(c.max(&login(ME, vec![dialog(3, ANNA, NOW - 100)]), NOW), Sign::SignedIn);
        assert!(c.cards(Source::Max).is_empty());
        let ask = |time| frame(128, 0, json!({ "chatId": 3, "message": max_text(ANNA, time), "unread": 1 }));
        assert_eq!(c.max(&ask(NOW + 1), NOW), Sign::SignedIn);
        c.max(&frame(32, 1, json!({ "contacts": [{ "id": ANNA, "names": [{ "name": "Анна ", "type": "ONEME" }] }] })), NOW);
        assert_eq!(names(&c, Source::Max), [("Анна".into(), "Привет".into())]);
        c.max(&frame(64, 1, json!({ "chatId": 3, "message": max_text(ME, NOW + 2), "unread": 0 })), NOW);
        assert!(c.cards(Source::Max).is_empty(), "answered in the window of the cat");
        c.max(&ask(NOW + 3), NOW);
        c.max(&frame(128, 0, json!({ "chatId": 3, "message": max_text(ME, NOW + 4) })), NOW);
        assert!(c.cards(Source::Max).is_empty(), "answered from a phone");
        c.max(&ask(NOW + 5), NOW);
        c.max(&login(ME, vec![dialog(3, ME, NOW + 6)]), NOW + 900);
        assert!(c.cards(Source::Max).is_empty(), "answered while the connection was broken");
    }

    #[test]
    fn max_groups_bots_and_codes_are_not_customers() {
        let mut service = dialog(7, 77, NOW + 1);
        service["options"] = json!({ "SERVICE_CHAT": true });
        let mut bot = dialog(8, 78, NOW + 1);
        bot["hasBots"] = json!(true);
        let mut group = dialog(9, 79, NOW + 1);
        group["type"] = json!("CHAT");
        let mut c = Chats::default();
        c.max(&login(ME, vec![dialog(3, ME, NOW)]), NOW);
        c.max(&login(ME, vec![service.clone(), bot, group]), NOW + 100);
        c.max(&frame(128, 0, json!({ "chatId": -5, "message": max_text(ANNA, NOW + 9) })), NOW + 101);
        c.max(&frame(128, 0, json!({ "chatId": 7, "chat": service, "message": max_text(77, NOW + 9) })), NOW + 101);
        assert!(c.cards(Source::Max).is_empty(), "{:?}", names(&c, Source::Max));
        c.max(&frame(128, 0, json!({ "chatId": 12, "message": max_text(ANNA, NOW + 9) })), NOW + 101);
        assert_eq!(c.cards(Source::Max).len(), 1, "a chat never seen before is a customer");
    }

    #[test]
    fn max_tells_when_nobody_is_signed_in() {
        let mut c = Chats::default();
        assert_eq!(c.max(&frame(288, 1, json!({ "qrLink": "x" })), NOW), Sign::SignedOut);
        assert_eq!(c.max(&frame(19, 3, json!({ "error": "login.token" })), NOW), Sign::SignedOut);
        assert_eq!(c.max(&json!(null), NOW), Sign::Nothing);
        c.max(&login(ME, vec![dialog(3, ME, NOW)]), NOW);
        c.max(&frame(128, 0, json!({ "chatId": 3, "message": max_text(ANNA, NOW + 1) })), NOW);
        c.max(&login(ME + 1, vec![dialog(4, ANNA, NOW)]), NOW + 100);
        assert!(c.cards(Source::Max).is_empty() && c.changed, "another account has its own chats");
    }

    #[test]
    fn state_survives_a_restart() {
        let mut c = vk(&[poll(json!([push(5, false, ANNA, "Привет \"!\"")]))]);
        c.meet(ANNA, "Анна".into());
        let again = Chats::parse(&c.print(NOW));
        assert_eq!(again.chats[&ANNA], c.chats[&ANNA]);
        assert_eq!((again.since, again.latest), (c.since, c.latest));
        assert_eq!(Chats::parse("nonsense"), Chats::default());
    }
}
