//! Letters in the Mail.ru inbox that nobody has answered, over IMAP. The mailbox is opened read-only.
use crate::{
    inbox::{Card, Key, Source},
    text::*,
    worker::{wait, Dismiss, Event, Fail, Res},
};
use schannel::{
    schannel_cred::{Direction, SchannelCred},
    tls_stream::Builder,
};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::mpsc::Receiver,
    time::Duration,
};

const HOST: &str = "imap.mail.ru";
const POLL: Duration = Duration::from_secs(20);
const NET: Duration = Duration::from_secs(25);
/// Older letters are not brought up again. Longer than the New Year holidays, when nobody looks.
const DEPTH: i64 = 14 * 86_400;
const MAX_LITERAL: usize = 1 << 20;
const WEB: &str = "https://e.mail.ru/inbox/";
const FIELDS: &str = "FROM TO CC SUBJECT MESSAGE-ID IN-REPLY-TO REFERENCES LIST-UNSUBSCRIBE PRECEDENCE AUTO-SUBMITTED";

#[derive(Clone, PartialEq, Debug)]
pub struct Account {
    pub address: String,
    pub password: String,
    /// Letters that came before the account was connected are not shown.
    pub since: i64,
}

struct Reply {
    text: String,
    literals: Vec<Vec<u8>>,
}

struct Imap<S: Read + Write> {
    io: BufReader<S>,
    tag: u32,
}

struct Letter {
    at: i64,
    from: (String, String),
    to: String,
    subject: String,
    id: String,
    replies_to: String,
    bulk: bool,
}

/// Letters already fetched, so that each is asked for once.
#[derive(Default)]
struct Folder {
    validity: u64,
    letters: HashMap<u64, Letter>,
}

fn net(e: std::io::Error) -> Fail {
    Fail::new(format!("нет связи с почтой ({})", e.kind()))
}

/// Size from a line that ends with "{123}".
fn literal(line: &str) -> Option<(usize, usize)> {
    let open = line.strip_suffix('}')?.rfind('{')?;
    Some((open, line[open + 1..line.len() - 1].parse().ok()?))
}

fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

impl<S: Read + Write> Imap<S> {
    fn new(io: S) -> Res<Self> {
        let mut imap = Self { io: BufReader::new(io), tag: 0 };
        let hello = imap.reply()?;
        if hello.text.starts_with("* OK") {
            Ok(imap)
        } else {
            Err(Fail::new("почта не отвечает как обычно".into()))
        }
    }

    fn reply(&mut self) -> Res<Reply> {
        let mut r = Reply { text: String::new(), literals: Vec::new() };
        loop {
            let mut line = Vec::new();
            if self.io.read_until(b'\n', &mut line).map_err(net)? == 0 {
                return Err(Fail::new("почта закрыла соединение".into()));
            }
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            let Some((cut, size)) = literal(line) else {
                r.text += line;
                return Ok(r);
            };
            if size > MAX_LITERAL {
                return Err(Fail::new("почта прислала слишком большой ответ".into()));
            }
            r.text += &line[..cut];
            let mut data = vec![0; size];
            self.io.read_exact(&mut data).map_err(net)?;
            r.literals.push(data);
        }
    }

    /// One command at a time: Mail.ru ignores commands sent before the previous answer.
    fn run(&mut self, command: &str) -> Res<Vec<Reply>> {
        self.tag += 1;
        let tag = format!("k{} ", self.tag);
        let io = self.io.get_mut();
        io.write_all(format!("{tag}{command}\r\n").as_bytes()).and_then(|_| io.flush()).map_err(net)?;
        let mut all = Vec::new();
        loop {
            let r = self.reply()?;
            match r.text.strip_prefix(&tag) {
                Some(end) if end.starts_with("OK") => return Ok(all),
                Some(end) => return Err(Fail::new(format!("почта отказала: {}", end.chars().take(80).collect::<String>()))),
                None => all.push(r),
            }
        }
    }

    fn login(&mut self, a: &Account) -> Res<()> {
        // A wrong password is not retried soon: the mailbox may get locked.
        self.run(&format!("LOGIN {} {}", quoted(&a.address), quoted(&a.password))).map(|_| ()).map_err(|e| {
            if e.text.contains("отказала") {
                Fail::slow("почта не приняла адрес или пароль".into())
            } else {
                e
            }
        })
    }

    fn sent_folder(&mut self) -> Res<Option<String>> {
        for command in ["XLIST \"\" \"*\"", "LIST \"\" \"*\""] {
            let Ok(list) = self.run(command) else { continue };
            let name = |r: &Reply| match r.text.strip_suffix('"') {
                Some(t) => t.rfind('"').map(|i| t[i + 1..].to_owned()),
                None => r.text.rsplit(' ').next().map(str::to_owned),
            };
            if let Some(r) = list.iter().find(|r| r.text.to_ascii_lowercase().contains("\\sent")) {
                return Ok(name(r));
            }
        }
        Ok(None)
    }

    fn refresh(&mut self, folder: &mut Folder, name: &str, filter: &str, since: i64) -> Res<()> {
        let opened = self.run(&format!("EXAMINE {}", quoted(name)))?;
        let validity = opened.iter().find_map(|r| number_after(&r.text, "UIDVALIDITY ")).unwrap_or(0);
        if validity != folder.validity {
            *folder = Folder { validity, ..Default::default() };
        }
        let found = self.run(&format!("UID SEARCH {filter}SINCE {}", imap_day(since)))?;
        let uids: HashSet<u64> =
            found.iter().filter_map(|r| r.text.strip_prefix("* SEARCH")).flat_map(|t| t.split_whitespace().filter_map(|n| n.parse().ok())).collect();
        folder.letters.retain(|uid, _| uids.contains(uid));
        let mut missing: Vec<u64> = uids.into_iter().filter(|u| !folder.letters.contains_key(u)).collect();
        missing.sort_unstable();
        for part in missing.chunks(50) {
            let set = part.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
            for r in self.run(&format!("UID FETCH {set} (UID INTERNALDATE BODY.PEEK[HEADER.FIELDS ({FIELDS})])"))? {
                if let Some((uid, letter)) = letter(&r) {
                    folder.letters.insert(uid, letter);
                }
            }
        }
        Ok(())
    }
}

fn number_after(text: &str, mark: &str) -> Option<u64> {
    let rest = &text[text.find(mark)? + mark.len()..];
    rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())].parse().ok()
}

fn letter(r: &Reply) -> Option<(u64, Letter)> {
    if !r.text.contains(" FETCH ") {
        return None;
    }
    let uid = number_after(&r.text, "UID ")?;
    let date = r.text.split_once("INTERNALDATE \"")?.1.split('"').next()?;
    let fields = headers(r.literals.first().map_or(&[][..], Vec::as_slice));
    let get = |name: &str| fields.iter().find(|(k, _)| k == name).map_or("", |(_, v)| v.as_str());
    let auto = get("auto-submitted");
    Some((
        uid,
        Letter {
            at: parse_imap_date(date)?,
            from: person(get("from")),
            to: format!("{} {}", get("to"), get("cc")).to_lowercase(),
            subject: decode_header(get("subject")),
            id: get("message-id").to_owned(),
            replies_to: format!("{} {}", get("in-reply-to"), get("references")),
            bulk: !get("list-unsubscribe").is_empty()
                || matches!(get("precedence").to_ascii_lowercase().as_str(), "bulk" | "list" | "junk")
                || !(auto.is_empty() || auto.eq_ignore_ascii_case("no")),
        },
    ))
}

/// Is this address among the recipients? Compared whole: anna@ya.ru is not joanna@ya.ru.
fn sent_to(recipients: &str, address: &str) -> bool {
    !address.is_empty() && recipients.split(|c: char| c.is_whitespace() || "<>,;:\"()".contains(c)).any(|r| r == address)
}

/// A letter is answered when a sent one refers to it, or went to the same person later.
fn waiting(inbox: &Folder, sent: &Folder, a: &Account) -> Vec<Card> {
    let own = a.address.to_lowercase();
    let answered =
        |l: &Letter| sent.letters.values().any(|s| (!l.id.is_empty() && s.replies_to.contains(&l.id)) || (s.at >= l.at && sent_to(&s.to, &l.from.1)));
    inbox
        .letters
        .iter()
        .filter(|(_, l)| l.at >= a.since && !l.bulk && l.from.1 != own && !answered(l))
        .map(|(uid, l)| Card {
            key: Key { source: Source::Mail, id: inbox.validity << 32 | uid },
            version: 0,
            title: l.from.0.clone(),
            body: if l.subject.trim().is_empty() { "Письмо без темы".into() } else { l.subject.clone() },
            at: instant_of(l.at),
            url: WEB.into(),
            by_hand: false,
        })
        .collect()
}

fn connect() -> Res<Imap<impl Read + Write>> {
    // The first address may be of a kind that does not work here, such as IPv6.
    let mut tcp = Err(Fail::new("не нашёл сервер почты".into()));
    for address in (HOST, 993).to_socket_addrs().map_err(net)? {
        tcp = TcpStream::connect_timeout(&address, NET).map_err(net);
        if tcp.is_ok() {
            break;
        }
    }
    let tcp = tcp?;
    tcp.set_read_timeout(Some(NET)).and_then(|_| tcp.set_write_timeout(Some(NET))).map_err(net)?;
    let cred = SchannelCred::builder().acquire(Direction::Outbound).map_err(net)?;
    let tls = Builder::new().domain(HOST).connect(cred, tcp).map_err(|_| Fail::new("почта: не удалось защитить соединение".into()))?;
    Imap::new(tls)
}

/// For the settings window: can we log in with these details?
pub fn check(a: &Account) -> Res<()> {
    let mut imap = connect()?;
    imap.login(a)?;
    imap.run("EXAMINE INBOX").map(|_| ())
}

fn session<S: Read + Write>(imap: &mut Imap<S>, a: &Account, orders: &Receiver<Dismiss>, emit: &impl Fn(Event)) -> Res<()> {
    imap.login(a)?;
    let sent_name = imap.sent_folder()?;
    let (mut inbox, mut sent) = (Folder::default(), Folder::default());
    loop {
        let since = a.since.max(unix_now() - DEPTH);
        imap.refresh(&mut inbox, "INBOX", "UNANSWERED ", since)?;
        if let Some(name) = &sent_name {
            imap.refresh(&mut sent, name, "", since)?;
        }
        emit(Event::Problem(None));
        emit(Event::Snapshot(waiting(&inbox, &sent, a)));
        if wait(orders, POLL, |_| {}) {
            return Ok(());
        }
    }
}

pub fn watch(a: Account, orders: Receiver<Dismiss>, emit: impl Fn(Event)) {
    loop {
        let worked = Cell::new(false);
        let told = |event| {
            worked.set(worked.get() || matches!(event, Event::Snapshot(_)));
            emit(event);
        };
        match connect().and_then(|mut imap| session(&mut imap, &a, &orders, &told)) {
            Ok(()) => return,
            // Servers close long connections from time to time. It is trouble only if a new one fails.
            Err(_) if worked.get() => {}
            Err(e) => {
                emit(Event::Problem(Some(e.text.clone())));
                if wait(&orders, e.retry, |_| {}) {
                    return;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::RefCell,
        collections::VecDeque,
        rc::Rc,
        sync::mpsc::{channel, Sender},
    };

    /// (uid, unix time, flags, headers)
    type Msg = (u64, i64, &'static str, String);

    #[derive(Default)]
    struct Mailbox {
        inbox: Vec<Msg>,
        sent: Vec<Msg>,
        commands: Vec<String>,
    }

    /// Answers like a small IMAP server, straight from the commands written to it.
    struct Fake {
        mailbox: Rc<RefCell<Mailbox>>,
        out: VecDeque<u8>,
        typed: String,
        in_sent: bool,
    }

    impl Fake {
        fn answer(&mut self, line: &str) {
            let (tag, command) = line.split_once(' ').unwrap();
            let mut m = self.mailbox.borrow_mut();
            m.commands.push(command.to_owned());
            let mut say = String::new();
            let mut end = "OK done";
            if command.starts_with("LOGIN") {
                if command != r#"LOGIN "shop@mail.ru" "pa\"ss""# {
                    end = "NO Authentication failed";
                }
            } else if command.starts_with("XLIST") {
                say = "* XLIST (\\HasNoChildren \\Inbox) \"/\" \"INBOX\"\r\n* XLIST (\\HasNoChildren \\Sent) \"/\" \"&BB4-\"\r\n".into();
            } else if command.starts_with("EXAMINE") {
                self.in_sent = command.contains("&BB4-");
                say = "* 3 EXISTS\r\n* OK [UIDVALIDITY 7] ok\r\n".into();
            } else if command.starts_with("UID SEARCH") {
                let all = if self.in_sent { &m.sent } else { &m.inbox };
                let day = command.rsplit(' ').next().unwrap();
                let since = parse_imap_date(&format!("{day} 00:00:00 +0000")).unwrap();
                let hits = all.iter().filter(|x| x.1 >= since && !(command.contains("UNANSWERED") && x.2.contains("Answered")));
                say = format!("* SEARCH{}\r\n", hits.map(|x| format!(" {}", x.0)).collect::<String>());
            } else if let Some(set) = command.strip_prefix("UID FETCH ") {
                let set: Vec<u64> = set.split(' ').next().unwrap().split(',').map(|n| n.parse().unwrap()).collect();
                for (uid, at, _, head) in if self.in_sent { &m.sent } else { &m.inbox } {
                    if set.contains(uid) {
                        let date = format!("{} 12:00:00 +0000", imap_day(*at));
                        say += &format!("* 1 FETCH (UID {uid} INTERNALDATE \"{date}\" BODY[HEADER.FIELDS (FROM)] {{{}}}\r\n{head})\r\n", head.len());
                    }
                }
            }
            self.out.extend(format!("{say}{tag} {end}\r\n").bytes());
        }
    }

    impl Read for Fake {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            self.out.read(buf)
        }
    }

    impl Write for Fake {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.typed += std::str::from_utf8(buf).unwrap();
            while let Some(i) = self.typed.find("\r\n") {
                let line = self.typed[..i].to_owned();
                self.typed.drain(..i + 2);
                self.answer(&line);
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn open(m: &Rc<RefCell<Mailbox>>) -> Imap<Fake> {
        Imap::new(Fake { mailbox: m.clone(), out: "* OK IMAP4 ready\r\n".bytes().collect(), typed: String::new(), in_sent: false }).unwrap()
    }

    fn account(password: &str) -> Account {
        Account { address: "shop@mail.ru".into(), password: password.into(), since: unix_now() - 2 * 86_400 }
    }

    /// Runs one polling round and returns the shown letters, newest uid last.
    fn round(m: &Rc<RefCell<Mailbox>>) -> Vec<(String, String)> {
        let (stop, orders): (Sender<Dismiss>, _) = channel();
        drop(stop);
        let shown = RefCell::new(Vec::new());
        session(&mut open(m), &account("pa\"ss"), &orders, &|e| {
            if let Event::Snapshot(mut cards) = e {
                cards.sort_by_key(|c| c.key.id);
                *shown.borrow_mut() = cards.into_iter().map(|c| (c.title, c.body)).collect();
            }
        })
        .unwrap();
        shown.into_inner()
    }

    fn head(from: &str, subject: &str, extra: &str) -> String {
        format!("From: {from}\r\nSubject: {subject}\r\n{extra}\r\n")
    }

    #[test]
    fn shows_letters_until_they_are_answered() {
        let now = unix_now();
        let m = Rc::new(RefCell::new(Mailbox::default()));
        m.borrow_mut().inbox = vec![
            (1, now, "", head("=?UTF-8?B?0JDQvdC90LA=?= <anna@ya.ru>", "=?UTF-8?B?0J/QtdGH0LDRgtGM?=", "Message-ID: <m1@ya.ru>\r\n")),
            (2, now, "", head("oleg@ya.ru", "", "Message-ID: <m2@ya.ru>\r\n")),
            (3, now, "", head("news@shop.ru", "Sale", "List-Unsubscribe: <mailto:x@shop.ru>\r\n")),
            (4, now - 30 * 86_400, "", head("old@ya.ru", "Old", "")),
            (5, now, "", head("Shop <shop@mail.ru>", "Note to self", "")),
            (6, now, "\\Answered", head("done@ya.ru", "Done", "")),
        ];
        let anna = ("Анна".to_owned(), "Печать".to_owned());
        assert_eq!(round(&m), [anna.clone(), ("oleg@ya.ru".into(), "Письмо без темы".into())]);

        m.borrow_mut().sent = vec![(1, now, "", head("shop@mail.ru", "Re:", "To: Other <x@ya.ru>\r\nIn-Reply-To: <m2@ya.ru>\r\n"))];
        assert_eq!(round(&m), std::slice::from_ref(&anna), "answered by reference");
        m.borrow_mut().sent.push((3, now, "", head("shop@mail.ru", "Hi", "To: joanna@ya.ru\r\n")));
        assert_eq!(round(&m), [anna], "a letter to a similar address is not an answer");
        m.borrow_mut().sent.push((2, now, "", head("shop@mail.ru", "New", "To: \"Anna\" <Anna@ya.ru>\r\n")));
        assert_eq!(round(&m), [], "answered by a new letter to the same person");
    }

    #[test]
    fn letters_wait_through_the_holidays() {
        let m = Rc::new(RefCell::new(Mailbox::default()));
        m.borrow_mut().inbox = vec![(1, unix_now() - 10 * 86_400, "", head("a@ya.ru", "Before the holidays", ""))];
        let since = Account { since: 0, ..account("pa\"ss") };
        let (stop, orders) = channel();
        drop(stop);
        let shown = Cell::new(0);
        session(&mut open(&m), &since, &orders, &|e| {
            if let Event::Snapshot(cards) = e {
                shown.set(cards.len());
            }
        })
        .unwrap();
        assert_eq!(shown.get(), 1);
    }

    #[test]
    fn mailbox_is_never_changed() {
        let m = Rc::new(RefCell::new(Mailbox::default()));
        m.borrow_mut().inbox = vec![(1, unix_now(), "", head("a@ya.ru", "x", ""))];
        round(&m);
        for c in &m.borrow().commands {
            assert!(["LOGIN", "XLIST", "EXAMINE", "UID SEARCH", "UID FETCH"].iter().any(|ok| c.starts_with(ok)), "{c}");
            assert!(!c.contains("BODY["), "reading without PEEK marks the letter as read: {c}");
        }
    }

    #[test]
    fn wrong_password_is_retried_slowly() {
        let m = Rc::new(RefCell::new(Mailbox::default()));
        let e = open(&m).login(&account("wrong")).unwrap_err();
        assert!(e.text.contains("пароль"));
        assert!(e.retry >= Duration::from_secs(300));
        assert!(!e.text.contains("wrong"));
    }

    #[test]
    #[ignore = "needs the internet"]
    fn online_server_answers() {
        assert!(connect().unwrap().run("CAPABILITY").unwrap()[0].text.contains("IMAP4"));
    }
}
