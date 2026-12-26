//! Conversations of the VK community that wait for an answer, and alerts to the owner.
use crate::{
    http,
    inbox::{Card, Key, Source},
    text::{instant_of, unix_now},
    worker::{Event, Fail, Order, Res},
};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    sync::mpsc::Receiver,
    time::Duration,
};

const POLL: Duration = Duration::from_secs(10);
const VERSION: &str = "5.199";

#[derive(Clone, PartialEq, Debug)]
pub struct Account {
    pub token: String,
    /// VK id of the community, 0 when not known yet.
    pub group: i64,
    pub name: String,
    /// VK id of the owner, 0 when alerts are off.
    pub owner: i64,
    /// Messages older than the connection are not shown.
    pub since: i64,
}

pub trait Api {
    fn call(&self, method: &str, params: &[(&str, String)]) -> Res<Value>;
}

pub struct Online<'a>(pub &'a str);

impl Api for Online<'_> {
    fn call(&self, method: &str, params: &[(&str, String)]) -> Res<Value> {
        let mut form = format!("v={VERSION}&access_token={}", http::encode(self.0));
        for (k, v) in params {
            form += &format!("&{k}={}", http::encode(v));
        }
        let text =
            http::post("api.vk.com", &format!("/method/{method}"), &form).map_err(|e| Fail::new(format!("нет связи с VK ({:08X})", e.code().0)))?;
        answer(serde_json::from_str(&text).map_err(|_| Fail::new("VK ответил непонятно".into()))?)
    }
}

fn answer(mut v: Value) -> Res<Value> {
    if v["error"].is_null() {
        return Ok(v["response"].take());
    }
    let e = &v["error"];
    Err(match e["error_code"].as_i64().unwrap_or(0) {
        5 | 27 => Fail::slow("VK не принял ключ сообщества".into()),
        7 | 15 => Fail::slow("у ключа сообщества нет права на сообщения".into()),
        901 | 902 => Fail::slow("владелец ещё не написал сообществу, тревогу не отправить".into()),
        code => Fail::new(format!("VK ответил ошибкой {code}: {}", e["error_msg"].as_str().unwrap_or("").chars().take(60).collect::<String>())),
    })
}

/// Id and name of the community the key belongs to.
pub fn group(api: &impl Api) -> Res<(i64, String)> {
    let v = api.call("groups.getById", &[])?;
    let g = if v["groups"].is_array() { &v["groups"][0] } else { &v[0] };
    let id = g["id"].as_i64().ok_or_else(|| Fail::slow("это не ключ сообщества".into()))?;
    Ok((id, g["name"].as_str().unwrap_or("").to_owned()))
}

/// For the setup window: does the key open the community's messages? Returns its id and name.
pub fn check(api: &impl Api) -> Res<(i64, String)> {
    let found = group(api)?;
    api.call("messages.getConversations", &[("count", "1".into())])?;
    Ok(found)
}

/// The owner's id from a link, a short name or a number.
pub fn owner_id(api: &impl Api, page: &str) -> Res<i64> {
    let name = page.trim().trim_end_matches('/').rsplit('/').next().unwrap_or("").trim_start_matches('@');
    let v = api.call("users.get", &[("user_ids", name.to_owned())])?;
    v[0]["id"].as_i64().ok_or_else(|| Fail::new("не нашёл такую страницу VK".into()))
}

/// VK drops a message with the same `once` number, so it is safe to send it again.
pub fn alert(api: &impl Api, owner: i64, once: i64, text: &str) -> Res<()> {
    api.call("messages.send", &[("user_id", owner.to_string()), ("random_id", once.to_string()), ("message", text.to_owned())]).map(|_| ())
}

/// Alerts on their way to the owner.
#[derive(Default)]
struct Alerts {
    unsent: VecDeque<(i64, String)>,
    /// Why the last one was not delivered.
    problem: Option<String>,
}

impl Alerts {
    /// After a broken connection the alert waits for the next round, after a refusal it is dropped.
    fn deliver(&mut self, api: &impl Api, owner: i64) {
        while let Some((once, text)) = self.unsent.front() {
            let sent = alert(api, owner, *once, text);
            let again = sent.as_ref().is_err_and(|e| !e.is_refusal());
            self.problem = sent.err().map(|e| e.text);
            if again {
                return;
            }
            self.unsent.pop_front();
        }
    }
}

enum State {
    Waiting,
    Answered,
    /// The last message was sent by the community itself, not by a person: look further back.
    Unclear,
}

/// Replies typed by an employee carry admin_author_id, automatic greetings do not.
fn state(message: &Value) -> State {
    if message["out"].as_i64() != Some(1) {
        State::Waiting
    } else if message["admin_author_id"].as_i64().is_some() {
        State::Answered
    } else {
        State::Unclear
    }
}

fn describe(m: &Value) -> String {
    let text = m["text"].as_str().unwrap_or("").replace('\n', " ");
    let files = m["attachments"].as_array().map(Vec::as_slice).unwrap_or_default();
    let first = files.first().map(|a| match a["type"].as_str().unwrap_or("") {
        "doc" => format!("📎 {}", a["doc"]["title"].as_str().unwrap_or("Файл")),
        "photo" => "📷 Фото".into(),
        "audio_message" => "🎤 Голосовое сообщение".into(),
        "sticker" => "Стикер".into(),
        _ => "📎 Вложение".into(),
    });
    let more = if files.len() > 1 { format!(" и ещё {}", files.len() - 1) } else { String::new() };
    match (text.trim(), first) {
        ("", Some(f)) => f + &more,
        ("", None) => "Новое сообщение".into(),
        (t, Some(f)) => format!("{t} {f}{more}"),
        (t, None) => t.to_owned(),
    }
}

fn name(answer: &Value, peer: i64) -> String {
    let find = |list: &str, id: i64| answer[list].as_array().and_then(|l| l.iter().find(|p| p["id"].as_i64() == Some(id)).cloned());
    let text = |v: &Value| v.as_str().unwrap_or("").to_owned();
    if peer > 0 {
        find("profiles", peer).map(|p| format!("{} {}", text(&p["first_name"]), text(&p["last_name"])).trim().to_owned())
    } else {
        find("groups", -peer).map(|g| text(&g["name"]))
    }
    .filter(|n| !n.is_empty())
    .unwrap_or_else(|| "Заказчик из VK".into())
}

/// Conversations resolved through their history: peer to (last message id, the message that waits).
type Resolved = HashMap<i64, (i64, Option<Value>)>;

fn waiting(api: &impl Api, a: &Account, group: i64, resolved: &mut Resolved) -> Res<Vec<Card>> {
    let v = api.call("messages.getConversations", &[("count", "50".into()), ("extended", "1".into())])?;
    let mut cards = Vec::new();
    for item in v["items"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let (peer, last) = (item["conversation"]["peer"]["id"].as_i64().unwrap_or(0), &item["last_message"]);
        if peer == 0 || peer == a.owner || last["date"].as_i64().unwrap_or(0) < a.since {
            continue;
        }
        let last_id = last["id"].as_i64().unwrap_or(0);
        let message = match state(last) {
            State::Waiting => Some(last.clone()),
            State::Answered => None,
            State::Unclear => match resolved.get(&peer) {
                Some((id, known)) if *id == last_id => known.clone(),
                _ => {
                    let h = api.call("messages.getHistory", &[("peer_id", peer.to_string()), ("count", "10".into())])?;
                    let decisive = h["items"].as_array().and_then(|l| l.iter().find(|m| !matches!(state(m), State::Unclear)));
                    let found = decisive.filter(|m| matches!(state(m), State::Waiting)).cloned();
                    resolved.insert(peer, (last_id, found.clone()));
                    found
                }
            },
        };
        let Some(m) = message.filter(|m| m["date"].as_i64().unwrap_or(0) >= a.since) else { continue };
        cards.push(Card {
            key: Key { source: Source::Community, id: peer as u64 },
            version: m["id"].as_u64().unwrap_or(0),
            title: name(&v, peer),
            body: describe(&m),
            at: instant_of(m["date"].as_i64().unwrap_or(0)),
            url: format!("https://vk.com/gim{group}?sel={peer}"),
            alerted: false,
        });
    }
    Ok(cards)
}

pub fn watch(a: Account, orders: Receiver<Order>, emit: impl Fn(Event)) {
    let api = Online(&a.token);
    let mut resolved = Resolved::new();
    let mut id = Some(a.group).filter(|g| *g != 0);
    let mut alerts = Alerts::default();
    loop {
        let round = (|| {
            let group = match id {
                Some(g) => g,
                None => *id.insert(group(&api)?.0),
            };
            waiting(&api, &a, group, &mut resolved)
        })();
        let pause = match round {
            Ok(cards) => {
                alerts.deliver(&api, a.owner);
                emit(Event::Problem(alerts.problem.clone()));
                emit(Event::Snapshot(cards));
                POLL
            }
            Err(e) => {
                emit(Event::Problem(Some(e.text)));
                e.retry
            }
        };
        let stop = Order::wait(&orders, pause, |order| {
            if let Order::Alert(text) = order {
                alerts.unsent.push_back((unix_now(), text));
                alerts.deliver(&api, a.owner);
            }
        });
        if stop {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    struct Fake {
        conversations: Value,
        history: Value,
        calls: RefCell<Vec<String>>,
    }

    impl Api for Fake {
        fn call(&self, method: &str, params: &[(&str, String)]) -> Res<Value> {
            self.calls.borrow_mut().push(format!("{method} {params:?}"));
            Ok(match method {
                "messages.getConversations" => self.conversations.clone(),
                "messages.getHistory" => self.history.clone(),
                _ => json!(1),
            })
        }
    }

    fn talk(peer: i64, last: Value) -> Value {
        json!({ "conversation": { "peer": { "id": peer, "type": "user" } }, "last_message": last })
    }

    fn fake(items: Value, history: Value) -> Fake {
        let profiles = json!([{ "id": 10, "first_name": "Анна", "last_name": "Петрова" }]);
        Fake { conversations: json!({ "items": items, "profiles": profiles }), history, calls: RefCell::default() }
    }

    fn account() -> Account {
        Account { token: "secret".into(), group: 42, name: String::new(), owner: 99, since: 1000 }
    }

    #[test]
    fn only_customers_without_an_answer_are_shown() {
        let api = fake(
            json!([
                talk(10, json!({ "id": 5, "date": 2000, "out": 0, "text": "Сколько стоит\nпечать?" })),
                talk(11, json!({ "id": 6, "date": 2000, "out": 1, "admin_author_id": 7, "text": "Ответили" })),
                talk(12, json!({ "id": 7, "date": 500, "out": 0, "text": "До подключения" })),
                talk(99, json!({ "id": 8, "date": 2000, "out": 0, "text": "Владелец" })),
            ]),
            json!({}),
        );
        let cards = waiting(&api, &account(), 42, &mut Resolved::new()).unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!((cards[0].title.as_str(), cards[0].body.as_str()), ("Анна Петрова", "Сколько стоит печать?"));
        assert_eq!(cards[0].url, "https://vk.com/gim42?sel=10");
        assert_eq!(cards[0].version, 5);
    }

    #[test]
    fn automatic_greeting_is_not_an_answer() {
        let auto = json!({ "id": 9, "date": 2001, "out": 1, "text": "Спасибо, скоро ответим" });
        let asked = json!({ "id": 8, "date": 2000, "out": 0, "text": "Работаете?" });
        let person = json!({ "id": 7, "date": 1900, "out": 1, "admin_author_id": 7, "text": "Да" });
        let api = fake(json!([talk(10, auto.clone())]), json!({ "items": [auto, asked, person] }));
        let mut resolved = Resolved::new();
        for _ in 0..3 {
            let cards = waiting(&api, &account(), 42, &mut resolved).unwrap();
            assert_eq!(cards[0].body, "Работаете?");
        }
        let asked_history = api.calls.borrow().iter().filter(|c| c.starts_with("messages.getHistory")).count();
        assert_eq!(asked_history, 1, "history is asked once per message");

        let person_first = json!({ "items": [{ "id": 9, "out": 1 }, { "id": 8, "out": 1, "admin_author_id": 7 }, { "id": 7, "out": 0 }] });
        let api = fake(json!([talk(10, json!({ "id": 9, "date": 2001, "out": 1 }))]), person_first);
        assert!(waiting(&api, &account(), 42, &mut Resolved::new()).unwrap().is_empty());
    }

    #[test]
    fn attachments_are_named() {
        let doc = json!({ "type": "doc", "doc": { "title": "диплом.pdf" } });
        assert_eq!(describe(&json!({ "text": "", "attachments": [doc, { "type": "photo" }] })), "📎 диплом.pdf и ещё 1");
        assert_eq!(describe(&json!({ "text": "Вот", "attachments": [{ "type": "photo" }] })), "Вот 📷 Фото");
        assert_eq!(describe(&json!({})), "Новое сообщение");
    }

    /// Answers with the given VK error codes one after another, then accepts everything.
    struct Refusing(RefCell<VecDeque<i64>>, RefCell<Vec<String>>);

    impl Api for Refusing {
        fn call(&self, _: &str, params: &[(&str, String)]) -> Res<Value> {
            match self.0.borrow_mut().pop_front() {
                Some(code) => answer(json!({ "error": { "error_code": code } })),
                None => {
                    self.1.borrow_mut().push(params[2].1.clone());
                    Ok(json!(1))
                }
            }
        }
    }

    #[test]
    fn alert_survives_a_broken_connection_but_not_a_refusal() {
        let mut alerts = Alerts::default();
        alerts.unsent.extend([(1, "first".into()), (2, "second".into())]);
        let api = Refusing(RefCell::new([10, 901].into()), RefCell::default());
        alerts.deliver(&api, 99);
        assert_eq!((alerts.unsent.len(), alerts.problem.is_some()), (2, true), "a server error: both wait");
        alerts.deliver(&api, 99);
        assert_eq!(*api.1.borrow(), ["second"], "the owner refused the first one");
        assert!(alerts.unsent.is_empty() && alerts.problem.is_none());

        alerts.unsent.push_back((3, "third".into()));
        alerts.deliver(&Refusing(RefCell::new([901].into()), RefCell::default()), 99);
        alerts.deliver(&api, 99);
        assert!(alerts.problem.is_some(), "the refusal stays visible until an alert gets through");
    }

    #[test]
    fn errors_are_explained() {
        let e = answer(json!({ "error": { "error_code": 5, "error_msg": "User authorization failed" } })).unwrap_err();
        assert!(e.text.contains("ключ") && e.retry >= Duration::from_secs(300));
        let e = answer(json!({ "error": { "error_code": 6, "error_msg": "Too many requests" } })).unwrap_err();
        assert!(e.retry < Duration::from_secs(60));
        assert_eq!(answer(json!({ "response": 5 })).unwrap(), json!(5));
    }

    #[test]
    #[ignore = "needs the internet"]
    fn online_wrong_key_is_refused() {
        let e = group(&Online("wrong")).unwrap_err();
        assert!(e.text.contains("ключ"), "{}", e.text);
    }
}
