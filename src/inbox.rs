//! Cards waiting for an answer, the cat's mood, sounds and alerts. No Windows calls here.
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

const NERVOUS: Duration = Duration::from_secs(3 * 60);
const ANGRY: Duration = Duration::from_secs(10 * 60);
const FURY: Duration = Duration::from_secs(15 * 60);
const RING_EVERY: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Source {
    /// Personal VK page, seen through browser notifications.
    Personal,
    /// VK community, seen through the VK API.
    Community,
    Mail,
}

impl Source {
    pub const ALL: [Source; 3] = [Source::Personal, Source::Community, Source::Mail];

    pub fn label(self) -> &'static str {
        match self {
            Source::Personal => "Личка",
            Source::Community => "Группа",
            Source::Mail => "Почта",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Key {
    pub source: Source,
    pub id: u64,
}

#[derive(Clone, Debug)]
pub struct Card {
    pub key: Key,
    /// Grows when the same customer writes again.
    pub version: u64,
    pub title: String,
    pub body: String,
    pub at: Instant,
    pub url: String,
    /// The owner has been told about it.
    pub alerted: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pose {
    Sleep,
    Awake,
    Nervous,
    Angry,
    /// Runs in circles with fire behind him.
    Fury,
    /// Some source cannot be seen.
    Blind,
    /// The queue has just become empty.
    Happy,
}

#[derive(Default)]
pub struct Inbox {
    /// Newest first.
    pub cards: Vec<Card>,
    /// Closed by an employee, must not come back with the next snapshot.
    dismissed: HashSet<(Key, u64)>,
    rang: Option<Instant>,
}

impl Inbox {
    pub fn add(&mut self, card: Card) {
        if self.cards.iter().any(|c| c.key == card.key) {
            return;
        }
        let place = self.cards.iter().position(|c| c.at <= card.at).unwrap_or(self.cards.len());
        self.cards.insert(place, card);
        self.rang = None;
    }

    /// Takes everything that waits in one source. Cards missing in the list have been answered.
    pub fn replace(&mut self, source: Source, list: Vec<Card>) {
        self.dismissed.retain(|(key, version)| key.source != source || list.iter().any(|c| c.key == *key && c.version == *version));
        let (old, rest) = std::mem::take(&mut self.cards).into_iter().partition(|c| c.key.source == source);
        self.cards = rest;
        let old: Vec<Card> = old;
        let rang = self.rang;
        let mut news = false;
        for mut card in list {
            if self.dismissed.contains(&(card.key, card.version)) {
                continue;
            }
            match old.iter().find(|c| c.key == card.key) {
                // The customer has been waiting since the first message, not since the last one.
                Some(before) => {
                    news |= before.version != card.version;
                    card.at = before.at.min(card.at);
                    card.alerted = before.alerted;
                }
                None => news = true,
            }
            self.add(card);
        }
        self.rang = if news { None } else { rang };
    }

    pub fn dismiss(&mut self, key: Key) {
        if let Some(i) = self.cards.iter().position(|c| c.key == key) {
            let card = self.cards.remove(i);
            // Personal ones are removed from Windows instead.
            if key.source != Source::Personal {
                self.dismissed.insert((key, card.version));
            }
        }
    }

    pub fn forget(&mut self, source: Source) {
        self.cards.retain(|c| c.key.source != source);
    }

    /// Closed cards as text, to keep them closed after a restart.
    pub fn dismissed_text(&self) -> String {
        self.dismissed.iter().map(|(k, version)| format!("{} {} {version}\n", k.source as u8, k.id)).collect()
    }

    pub fn load_dismissed(&mut self, text: &str) {
        self.dismissed = text
            .lines()
            .filter_map(|l| {
                let mut n = l.split(' ').map(|v| v.parse::<u64>().ok());
                let source = *Source::ALL.get(n.next()?? as usize)?;
                Some((Key { source, id: n.next()?? }, n.next()??))
            })
            .collect();
    }

    /// The card that has waited longest.
    fn wait(&self, now: Instant) -> Option<Duration> {
        self.cards.last().map(|c| now.saturating_duration_since(c.at))
    }

    pub fn pose(&self, now: Instant, blind: bool, happy: bool) -> Pose {
        match self.wait(now) {
            Some(age) if age >= FURY => Pose::Fury,
            Some(age) if age >= ANGRY => Pose::Angry,
            Some(age) if age >= NERVOUS => Pose::Nervous,
            Some(_) => Pose::Awake,
            None if blind => Pose::Blind,
            None if happy => Pose::Happy,
            None => Pose::Sleep,
        }
    }

    /// True when a sound is due: at once for news, then every minute after three minutes of waiting.
    pub fn ring(&mut self, now: Instant) -> bool {
        let due = match (self.wait(now), self.rang) {
            (None, _) => false,
            (_, None) => true,
            (Some(age), Some(t)) => age >= NERVOUS && now.saturating_duration_since(t) >= RING_EVERY,
        };
        if due {
            self.rang = Some(now);
        }
        due
    }

    /// A message for the owner about customers who have waited too long. Each card is reported once.
    pub fn alert(&mut self, now: Instant, point: &str) -> Option<String> {
        let late: Vec<String> = self
            .cards
            .iter_mut()
            .filter(|c| !c.alerted && now.saturating_duration_since(c.at) >= ANGRY)
            .map(|c| {
                c.alerted = true;
                format!("• {} ({}), {}", c.title, c.key.source.label().to_lowercase(), ago(now.saturating_duration_since(c.at)))
            })
            .collect();
        let point = if point.trim().is_empty() { "Копицентр" } else { point.trim() };
        (!late.is_empty()).then(|| format!("{point}: заказчику долго не отвечают\n{}", late.join("\n")))
    }
}

pub fn ago(age: Duration) -> String {
    match age.as_secs() / 60 {
        0 => "сейчас".into(),
        m @ 1..=59 => format!("{m} мин"),
        m if m < 24 * 60 => format!("{} ч", m / 60),
        m => format!("{} дн", m / (24 * 60)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(source: Source, id: u64, version: u64, at: Instant) -> Card {
        Card { key: Key { source, id }, version, title: format!("Имя{id}"), body: String::new(), at, url: String::new(), alerted: false }
    }
    fn min(m: u64) -> Duration {
        Duration::from_secs(m * 60)
    }
    fn ids(i: &Inbox) -> Vec<u64> {
        i.cards.iter().map(|c| c.key.id).collect()
    }
    use Source::*;

    #[test]
    fn pose_follows_the_oldest_card() {
        let t = Instant::now();
        let mut i = Inbox::default();
        assert_eq!(i.pose(t, false, false), Pose::Sleep);
        assert_eq!(i.pose(t, false, true), Pose::Happy);
        assert_eq!(i.pose(t, true, true), Pose::Blind);
        i.add(card(Personal, 1, 0, t));
        assert_eq!(i.pose(t + min(2), true, false), Pose::Awake, "waiting customers matter more than a lost source");
        i.add(card(Personal, 2, 0, t + min(3)));
        assert_eq!(i.pose(t + min(3), false, false), Pose::Nervous);
        assert_eq!(i.pose(t + min(10), false, false), Pose::Angry);
        assert_eq!(i.pose(t + min(15), false, false), Pose::Fury);
        i.dismiss(Key { source: Personal, id: 1 });
        assert_eq!(i.pose(t + min(4), false, false), Pose::Awake);
    }

    #[test]
    fn cards_are_unique_and_newest_first() {
        let t = Instant::now();
        let mut i = Inbox::default();
        for (id, m) in [(1, 1), (2, 5), (3, 3), (2, 9)] {
            i.add(card(Personal, id, 0, t + min(m)));
        }
        assert_eq!(ids(&i), [2, 3, 1]);
    }

    #[test]
    fn answered_cards_leave_and_other_sources_stay() {
        let t = Instant::now();
        let mut i = Inbox::default();
        i.add(card(Personal, 1, 0, t));
        i.replace(Mail, vec![card(Mail, 5, 0, t + min(1)), card(Mail, 6, 0, t + min(2))]);
        assert_eq!(ids(&i), [6, 5, 1]);
        i.replace(Mail, vec![card(Mail, 6, 0, t + min(2))]);
        assert_eq!(ids(&i), [6, 1]);
        i.replace(Mail, vec![]);
        assert_eq!(ids(&i), [1]);
    }

    #[test]
    fn closed_card_stays_closed_until_the_customer_writes_again() {
        let t = Instant::now();
        let key = Key { source: Community, id: 7 };
        let mut i = Inbox::default();
        i.replace(Community, vec![card(Community, 7, 100, t)]);
        i.dismiss(key);
        i.replace(Community, vec![card(Community, 7, 100, t)]);
        assert!(i.cards.is_empty());

        let mut restarted = Inbox::default();
        restarted.load_dismissed(&(i.dismissed_text() + "garbage\n9 1 1\n1 2\n"));
        restarted.replace(Mail, vec![]);
        restarted.replace(Community, vec![card(Community, 7, 100, t)]);
        assert!(restarted.cards.is_empty(), "stays closed after a restart");

        restarted.replace(Community, vec![card(Community, 7, 101, t)]);
        assert_eq!(ids(&restarted), [7]);
    }

    #[test]
    fn second_message_rings_but_keeps_the_waiting_time() {
        let t = Instant::now();
        let mut i = Inbox::default();
        i.replace(Community, vec![card(Community, 7, 1, t)]);
        assert!(i.ring(t));
        i.replace(Community, vec![card(Community, 7, 1, t)]);
        assert!(!i.ring(t + min(1)), "the same snapshot is not news");
        i.replace(Community, vec![card(Community, 7, 2, t + min(2))]);
        assert!(i.ring(t + min(2)));
        assert_eq!(i.cards[0].at, t);
    }

    #[test]
    fn sound_repeats_only_while_nobody_answers() {
        let t = Instant::now();
        let mut i = Inbox::default();
        assert!(!i.ring(t));
        i.add(card(Personal, 1, 0, t));
        assert!(i.ring(t));
        assert!(!i.ring(t + min(2)), "quiet for the first three minutes");
        assert!(i.ring(t + min(3)));
        assert!(!i.ring(t + min(3) + Duration::from_secs(30)));
        assert!(i.ring(t + min(4)));
        i.dismiss(Key { source: Personal, id: 1 });
        assert!(!i.ring(t + min(30)));
    }

    #[test]
    fn owner_hears_about_each_customer_once() {
        let t = Instant::now();
        let mut i = Inbox::default();
        i.replace(Mail, vec![card(Mail, 1, 0, t)]);
        assert_eq!(i.alert(t + min(9), "Ленина 5"), None);
        let text = i.alert(t + min(10), "Ленина 5").unwrap();
        assert_eq!(text, "Ленина 5: заказчику долго не отвечают\n• Имя1 (почта), 10 мин");
        i.replace(Mail, vec![card(Mail, 1, 0, t)]);
        assert_eq!(i.alert(t + min(11), "Ленина 5"), None);
    }

    #[test]
    fn ago_is_short() {
        for (m, text) in [(0, "сейчас"), (1, "1 мин"), (59, "59 мин"), (60, "1 ч"), (24 * 60, "1 дн")] {
            assert_eq!(ago(min(m)), text);
        }
    }
}
