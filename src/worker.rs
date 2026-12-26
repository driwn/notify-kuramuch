//! What the background threads and the window say to each other.
use crate::inbox::{Card, Key};
use std::{
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

pub enum Event {
    /// One new card.
    Card(Card),
    /// All cards of the source: those missing here have been answered.
    Snapshot(Vec<Card>),
    /// Why the source cannot be seen right now, or None when all is well.
    Problem(Option<String>),
}

pub enum Order {
    /// The employee closed this card.
    Dismiss(Key),
    /// Tell the owner that customers are waiting.
    Alert(String),
}

impl Order {
    /// Handles orders for the given time. True when the window no longer needs this thread.
    pub fn wait(orders: &Receiver<Order>, time: Duration, mut handle: impl FnMut(Order)) -> bool {
        let end = Instant::now() + time;
        loop {
            match orders.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(order) => handle(order),
                Err(RecvTimeoutError::Timeout) => return false,
                Err(RecvTimeoutError::Disconnected) => return true,
            }
        }
    }
}

const REFUSED: Duration = Duration::from_secs(600);

#[derive(Debug)]
pub struct Fail {
    /// For the employee, never contains passwords or keys.
    pub text: String,
    pub retry: Duration,
}

pub type Res<T> = Result<T, Fail>;

impl Fail {
    pub fn new(text: String) -> Self {
        Self { text, retry: Duration::from_secs(20) }
    }

    /// For refusals that will not pass by themselves, such as a wrong password.
    pub fn slow(text: String) -> Self {
        Self { text, retry: REFUSED }
    }

    pub fn is_refusal(&self) -> bool {
        self.retry == REFUSED
    }
}
