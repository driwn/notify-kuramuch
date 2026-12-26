//! Personal Telegram chats that wait for an answer, seen by the owner's bot in Secretary Mode.
use crate::{
    http,
    inbox::{Card, Key, Source},
    registry, settings,
    text::{instant_of, unix_now},
    worker::{wait, Dismiss, Event, Fail, Res},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap},
    sync::mpsc::Receiver,
    time::Duration,
};
use windows::Win32::System::Registry::HKEY_CLASSES_ROOT;

const POLL: Duration = Duration::from_secs(10);
const FILE: &str = "telegram.txt";
/// Telegram keeps what the bot has not read for a day, then drops it.
const KEPT: i64 = 23 * 3600;
/// The bot answers "getUpdates" with this many at most.
const PAGE: usize = 100;
/// Login codes come from here, they are not for the screen.
const SERVICE: i64 = 777_000;
/// The place of the reminder among the chats, no chat has this id.
const REMINDER: i64 = 0;

#[derive(Clone, PartialEq, Debug)]
pub struct Account {
    pub token: String,
    /// The bot's name without @.
    pub bot: String,
}

pub trait Api {
    fn call(&self, method: &str, params: &[(&str, String)]) -> Res<Value>;
}

pub struct Online<'a>(pub &'a str);

impl Api for Online<'_> {
    fn call(&self, method: &str, params: &[(&str, String)]) -> Res<Value> {
        // The key is a part of the address, so nothing else may get there.
        if !self.0.contains(':') || !self.0.chars().all(|c| c.is_ascii_alphanumeric() || ":_-".contains(c)) {
            return Err(refused());
        }
        let form: Vec<String> = params.iter().map(|(k, v)| format!("{k}={}", http::encode(v))).collect();
        let text = http::post("api.telegram.org", &format!("/bot{}/{method}", self.0), &form.join("&"))
            .map_err(|e| Fail::new(format!("нет связи с Telegram, проверьте VPN ({:08X})", e.code().0)))?;
        answer(serde_json::from_str(&text).map_err(|_| Fail::new("Telegram ответил непонятно".into()))?)
    }
}

fn refused() -> Fail {
    Fail::slow("Telegram не принял ключ бота".into())
}

fn answer(mut v: Value) -> Res<Value> {
    if v["ok"] == true {
        return Ok(v["result"].take());
    }
    Err(match v["error_code"].as_i64().unwrap_or(0) {
        401 | 404 => refused(),
        409 => Fail::slow("этот бот Telegram занят другой программой, нужен отдельный".into()),
        429 => Fail {
            retry: Duration::from_secs(v["parameters"]["retry_after"].as_u64().unwrap_or(60)),
            ..Fail::new("Telegram просит подождать".into())
        },
        code => Fail::new(format!("Telegram ответил ошибкой {code}")),
    })
}

fn updates(api: &impl Api, offset: i64) -> Res<Vec<Value>> {
    let wanted = json!(["business_connection", "business_message"]).to_string();
    let mut params = vec![("allowed_updates", wanted)];
    if offset != 0 {
        params.push(("offset", offset.to_string()));
    }
    Ok(api.call("getUpdates", &params)?.as_array().cloned().unwrap_or_default())
}

/// For the setup window: does the key work, may the bot see chats? Returns the bot's name.
pub fn check(api: &impl Api) -> Res<String> {
    let me = api.call("getMe", &[])?;
    let bot = me["username"].as_str().unwrap_or("").to_owned();
    if me["can_connect_to_business"] != true {
        return Err(Fail::slow(format!("у бота @{bot} не включён Secretary Mode")));
    }
    updates(api, 0)?;
    Ok(bot)
}

#[derive(Clone, PartialEq, Debug, Default)]
struct Chat {
    name: String,
    /// The public name for a link, may be empty.
    link: String,
    text: String,
    /// The last message, and when the first unanswered one came.
    message: i64,
    since: i64,
}

/// Telegram gives every message once, so everything that waits is kept here and on the disk.
#[derive(Clone, PartialEq, Debug, Default)]
struct State {
    /// Which bot this is about.
    bot: String,
    /// Where to read on, 0 when Telegram has nothing old left.
    offset: i64,
    /// When Telegram was last asked.
    asked: i64,
    /// The owner's own messages do come: a chat leaves by itself once answered.
    sees_answers: bool,
    /// Connections of the bot: whose account it is and whether the bot is still allowed there.
    accounts: HashMap<String, (i64, bool)>,
    chats: BTreeMap<i64, Chat>,
}

impl State {
    fn print(&self) -> String {
        let accounts: Vec<Value> = self.accounts.iter().map(|(id, (user, on))| json!([id, user, on])).collect();
        let chats: Vec<Value> = self.chats.iter().map(|(id, c)| json!([id, c.name, c.link, c.text, c.message, c.since])).collect();
        json!({ "bot": self.bot, "offset": self.offset, "asked": self.asked, "answers": self.sees_answers, "accounts": accounts, "chats": chats })
            .to_string()
    }

    /// What was saved about another bot is of no use.
    fn parse(text: &str, bot: &str) -> Self {
        let v: Value = serde_json::from_str(text).unwrap_or_default();
        if v["bot"] != bot {
            return Self { bot: bot.to_owned(), ..Default::default() };
        }
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        let (number, word) = (|v: &Value| v.as_i64().unwrap_or(0), |v: &Value| v.as_str().unwrap_or("").to_owned());
        Self {
            bot: bot.to_owned(),
            offset: number(&v["offset"]),
            asked: number(&v["asked"]),
            sees_answers: v["answers"] == true,
            accounts: list(&v["accounts"]).iter().map(|a| (word(&a[0]), (number(&a[1]), a[2] == true))).collect(),
            chats: list(&v["chats"])
                .iter()
                .map(|c| {
                    (number(&c[0]), Chat { name: word(&c[1]), link: word(&c[2]), text: word(&c[3]), message: number(&c[4]), since: number(&c[5]) })
                })
                .collect(),
        }
    }

    /// After a day without the program some messages are lost for good: somebody has to look himself.
    fn remind(&mut self, now: i64) {
        if self.asked != 0 && now - self.asked > KEPT {
            let text = "Компьютер был выключен больше суток, часть сообщений я мог пропустить".into();
            self.chats.insert(REMINDER, Chat { name: "Посмотрите Telegram сами".into(), text, message: now, since: now, ..Default::default() });
        }
    }

    fn take(&mut self, api: &impl Api, update: &Value) -> Res<()> {
        let c = &update["business_connection"];
        if let (Some(id), Some(user)) = (c["id"].as_str(), c["user"]["id"].as_i64()) {
            self.accounts.insert(id.to_owned(), (user, c["is_enabled"] == true));
        }
        let m = &update["business_message"];
        let (Some(connection), Some(chat), Some(from)) = (m["business_connection_id"].as_str(), m["chat"]["id"].as_i64(), m["from"]["id"].as_i64())
        else {
            return Ok(());
        };
        let owner = match self.accounts.get(connection) {
            Some((user, true)) => *user,
            // The connection is older than what Telegram has kept for us.
            _ => {
                let c = api.call("getBusinessConnection", &[("business_connection_id", connection.to_owned())])?;
                let user = c["user"]["id"].as_i64().ok_or_else(|| Fail::new("Telegram ответил непонятно".into()))?;
                self.accounts.insert(connection.to_owned(), (user, c["is_enabled"] == true));
                user
            }
        };
        if from == owner {
            // Greetings, scheduled messages and other bots are not an answer of a person.
            if m["is_from_offline"] != true && m["sender_business_bot"].is_null() {
                self.sees_answers = true;
                self.chats.remove(&chat);
            }
        } else if chat != SERVICE && m["from"]["is_bot"] != true {
            let word = |v: &Value| v.as_str().unwrap_or("").to_owned();
            let name = format!("{} {}", word(&m["chat"]["first_name"]), word(&m["chat"]["last_name"])).trim().to_owned();
            let entry = self.chats.entry(chat).or_insert_with(|| Chat { since: m["date"].as_i64().unwrap_or(0), ..Default::default() });
            entry.name = if name.is_empty() { "Заказчик из Telegram".into() } else { name };
            entry.link = word(&m["chat"]["username"]);
            entry.text = describe(m);
            entry.message = m["message_id"].as_i64().unwrap_or(0);
        }
        Ok(())
    }

    /// Reads everything new. Telegram forgets an update only when the next request goes past it.
    fn refresh(&mut self, api: &impl Api, now: i64) -> Res<()> {
        loop {
            let list = updates(api, self.offset)?;
            self.asked = now;
            for u in &list {
                self.take(api, u)?;
                self.offset = u["update_id"].as_i64().map_or(self.offset, |id| id + 1);
            }
            if list.is_empty() {
                // Everything before is confirmed. After a quiet week Telegram may start counting from
                // a smaller number, and with the old place new messages would be lost.
                self.offset = 0;
            }
            if list.len() < PAGE {
                return Ok(());
            }
        }
    }

    /// Why nothing will come although Telegram answers.
    fn problem(&self) -> Option<String> {
        if self.accounts.is_empty() {
            Some("бот ещё не подключён к вашему Telegram: «Автоматизация чатов»".into())
        } else {
            self.accounts.values().all(|(_, on)| !on).then(|| "бота отключили от вашего Telegram: «Автоматизация чатов»".into())
        }
    }

    fn cards(&self, program: Option<&str>) -> Vec<Card> {
        self.chats
            .iter()
            .map(|(id, c)| Card {
                key: Key { source: Source::Telegram, id: *id as u64 },
                version: c.message as u64,
                title: c.name.clone(),
                body: c.text.clone(),
                at: instant_of(c.since),
                url: match program {
                    Some(_) if !c.link.is_empty() => format!("tg://resolve?domain={}", c.link),
                    Some(path) => path.to_owned(),
                    None => format!("https://web.telegram.org/a/#{id}"),
                },
                by_hand: *id == REMINDER || !self.sees_answers,
            })
            .collect()
    }
}

fn describe(m: &Value) -> String {
    let file = if let Some(name) = m["document"]["file_name"].as_str() {
        format!("📎 {name}")
    } else {
        let kinds = [
            ("photo", "📷 Фото"),
            ("voice", "🎤 Голосовое сообщение"),
            ("video", "🎬 Видео"),
            ("video_note", "🎬 Видеосообщение"),
            ("sticker", "Стикер"),
            ("document", "📎 Файл"),
            ("contact", "👤 Контакт"),
            ("location", "📍 Место на карте"),
        ];
        kinds.iter().find(|(k, _)| !m[*k].is_null()).map_or(String::new(), |(_, t)| t.to_string())
    };
    let text = m["text"].as_str().or(m["caption"].as_str()).unwrap_or("").replace('\n', " ");
    match (text.trim(), file.is_empty()) {
        ("", true) => "Новое сообщение".into(),
        ("", false) => file,
        (t, true) => t.to_owned(),
        (t, false) => format!("{t} {file}"),
    }
}

/// Telegram Desktop on this computer, if it is installed.
pub fn program() -> Option<String> {
    let command = registry::get_text(HKEY_CLASSES_ROOT, "tg\\shell\\open\\command", "")?;
    let path = command.strip_prefix('"')?.split('"').next()?.to_owned();
    std::path::Path::new(&path).exists().then_some(path)
}

fn save(s: &State) {
    settings::save_secret(FILE, &s.print());
}

/// A new bot starts from scratch.
pub fn forget() {
    settings::save_secret(FILE, "");
}

pub fn watch(a: Account, orders: Receiver<Dismiss>, emit: impl Fn(Event)) {
    let api = Online(&a.token);
    let mut state = State::parse(&settings::load_secret(FILE).unwrap_or_default(), &a.bot);
    let mut saved = state.clone();
    state.remind(unix_now());
    loop {
        let round = state.refresh(&api, unix_now());
        // The time alone is written once an hour, the disk is not for every round.
        if (State { asked: 0, ..state.clone() }) != (State { asked: 0, ..saved.clone() }) || state.asked - saved.asked > 3600 {
            save(&state);
            saved = state.clone();
        }
        let pause = match round {
            Ok(()) => {
                emit(Event::Problem(state.problem()));
                emit(Event::Snapshot(state.cards(program().as_deref())));
                POLL
            }
            Err(e) => {
                emit(Event::Problem(Some(e.text)));
                e.retry
            }
        };
        let stop = wait(&orders, pause, |Dismiss(key)| {
            state.chats.remove(&(key.id as i64));
            save(&state);
            saved = state.clone();
        });
        if stop {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Fake {
        /// Answers of getUpdates, one after another.
        updates: RefCell<Vec<Value>>,
        calls: RefCell<Vec<String>>,
    }

    impl Api for Fake {
        fn call(&self, method: &str, params: &[(&str, String)]) -> Res<Value> {
            self.calls.borrow_mut().push(format!("{method} {params:?}"));
            Ok(match method {
                "getUpdates" if self.updates.borrow().is_empty() => json!([]),
                "getUpdates" => self.updates.borrow_mut().remove(0),
                "getBusinessConnection" => json!({ "id": "c", "user": { "id": 1 }, "is_enabled": true }),
                _ => json!({ "username": "kuramych_bot", "can_connect_to_business": true }),
            })
        }
    }

    fn message(update: i64, chat: i64, from: i64, more: Value) -> Value {
        let mut m = json!({
            "message_id": update * 10, "date": 1000 + update, "business_connection_id": "c",
            "chat": { "id": chat, "first_name": "Анна", "last_name": "Петрова", "username": "anna" }, "from": { "id": from, "is_bot": false }
        });
        m.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        json!({ "update_id": update, "business_message": m })
    }

    fn after(list: Vec<Value>) -> State {
        let api = Fake { updates: vec![json!(list)].into(), ..Default::default() };
        let mut s = State::default();
        s.refresh(&api, 5000).unwrap();
        s
    }

    #[test]
    fn a_chat_waits_until_the_owner_answers() {
        let mut s = after(vec![message(1, 7, 7, json!({ "text": "Сколько\nстоит?" })), message(2, 7, 7, json!({ "text": "Ау" }))]);
        let cards = s.cards(None);
        assert_eq!((cards.len(), cards[0].title.as_str(), cards[0].body.as_str()), (1, "Анна Петрова", "Ау"));
        assert_eq!((s.chats[&7].since, cards[0].version, s.offset), (1001, 20, 3), "waits since the first message");
        assert!(cards[0].by_hand, "no answer of the owner has ever been seen, so the card may be stuck");

        let api = Fake { updates: vec![json!([message(3, 7, 1, json!({ "text": "100 рублей" }))])].into(), ..Default::default() };
        s.refresh(&api, 5000).unwrap();
        assert!(s.chats.is_empty() && s.sees_answers);
        assert!(api.calls.borrow()[0].contains("(\"offset\", \"3\")"), "{:?}", api.calls.borrow());
        assert_eq!(s.offset, 4);
        s.refresh(&api, 5000).unwrap();
        assert_eq!(s.offset, 0, "nothing old is left, so smaller numbers are welcome again");
    }

    #[test]
    fn greetings_and_bots_are_not_answers() {
        let ask = || message(1, 7, 7, json!({ "text": "Работаете?" }));
        assert_eq!(after(vec![ask(), message(2, 7, 1, json!({ "is_from_offline": true }))]).chats.len(), 1);
        assert_eq!(after(vec![ask(), message(2, 7, 1, json!({ "sender_business_bot": { "id": 5 } }))]).chats.len(), 1);
        assert_eq!(after(vec![ask(), message(2, 8, 1, json!({}))]).chats.len(), 1, "an answer to somebody else");
        assert!(after(vec![message(1, SERVICE, SERVICE, json!({ "text": "Код для входа: 12345" }))]).chats.is_empty());
        assert!(after(vec![message(1, 9, 9, json!({ "from": { "id": 9, "is_bot": true } }))]).chats.is_empty());
    }

    #[test]
    fn nothing_is_lost_when_the_connection_breaks() {
        struct Broken;
        impl Api for Broken {
            fn call(&self, method: &str, _: &[(&str, String)]) -> Res<Value> {
                match method {
                    "getUpdates" => Ok(json!([message(4, 7, 7, json!({}))])),
                    _ => Err(Fail::new("нет связи".into())),
                }
            }
        }
        let mut s = State::default();
        assert!(s.refresh(&Broken, 5000).is_err());
        assert_eq!(s.offset, 0, "the update is asked for again");
    }

    #[test]
    fn many_updates_are_read_at_once() {
        let page = |from: i64| json!((from..from + PAGE as i64).map(|i| message(i, i, i, json!({}))).collect::<Vec<_>>());
        let api = Fake { updates: vec![page(1000), page(2000)].into(), ..Default::default() };
        let mut s = State::default();
        s.refresh(&api, 5000).unwrap();
        assert_eq!(s.chats.len(), 200);
    }

    #[test]
    fn state_survives_a_restart() {
        let mut s = after(vec![message(1, 7, 7, json!({ "text": "Привет \"!\"" }))]);
        s.remind(5000 + KEPT + 1);
        assert_eq!(State::parse(&s.print(), ""), s);
        assert_eq!(State::parse("", ""), State::default());
        assert_eq!(State::parse(&s.print(), "new_bot"), State { bot: "new_bot".into(), ..Default::default() });
        assert!(s.cards(None).iter().any(|c| c.title.contains("сами") && c.by_hand), "a long break is reported");
        let mut fresh = after(vec![]);
        fresh.remind(5000 + 3600);
        assert!(fresh.chats.is_empty());
    }

    #[test]
    fn a_disconnected_bot_is_noticed() {
        assert!(State::default().problem().unwrap().contains("ещё не"));
        let connection = |on: bool| json!({ "update_id": 1, "business_connection": { "id": "c", "user": { "id": 1 }, "is_enabled": on } });
        assert_eq!(after(vec![connection(true)]).problem(), None);
        assert!(after(vec![connection(false)]).problem().unwrap().contains("отключили"));
    }

    #[test]
    fn cards_open_the_right_chat() {
        let mut s = after(vec![message(1, 7, 7, json!({}))]);
        assert_eq!(s.cards(None)[0].url, "https://web.telegram.org/a/#7");
        assert_eq!(s.cards(Some("C:\\T\\Telegram.exe"))[0].url, "tg://resolve?domain=anna");
        s.chats.get_mut(&7).unwrap().link.clear();
        assert_eq!(s.cards(Some("C:\\T\\Telegram.exe"))[0].url, "C:\\T\\Telegram.exe");
    }

    #[test]
    fn refusals_are_explained() {
        let fail = |code: i64| answer(json!({ "ok": false, "error_code": code, "parameters": { "retry_after": 7 } })).unwrap_err();
        assert!(fail(401).is_refusal() && fail(409).text.contains("отдельный"));
        assert_eq!(fail(429).retry, Duration::from_secs(7));
        assert!(!fail(502).is_refusal());
        assert!(Online("../x").call("getMe", &[]).unwrap_err().is_refusal(), "a wrong key does not reach the network");
        assert_eq!(check(&Fake::default()).unwrap(), "kuramych_bot");
    }

    #[test]
    fn attachments_are_named() {
        assert_eq!(describe(&json!({ "document": { "file_name": "диплом.pdf" }, "caption": "Вот" })), "Вот 📎 диплом.pdf");
        assert_eq!(describe(&json!({ "photo": [] })), "📷 Фото");
        assert_eq!(describe(&json!({})), "Новое сообщение");
    }

    #[test]
    #[ignore = "needs the internet"]
    fn online_wrong_bot_key_is_refused() {
        let e = check(&Online("1:wrong")).unwrap_err();
        assert!(e.text.contains("ключ"), "{}", e.text);
    }
}
