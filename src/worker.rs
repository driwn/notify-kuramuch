//! What the background threads and the window say to each other.
use crate::inbox::{Card, Key};
use std::{
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};

pub enum Event {
    /// All cards of the source: those missing here have been answered.
    Snapshot(Vec<Card>),
    /// An account has been signed in to: its messages come from now on.
    SignedIn,
    /// Why the source cannot be seen right now, or None when all is well.
    Problem(Option<String>),
}

/// The employee closed this card.
pub struct Dismiss(pub Key);

/// Handles closed cards for the given time. True when the window no longer needs this thread.
pub fn wait(orders: &Receiver<Dismiss>, time: Duration, mut handle: impl FnMut(Dismiss)) -> bool {
    let end = Instant::now() + time;
    loop {
        match orders.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(order) => handle(order),
            Err(RecvTimeoutError::Timeout) => return false,
            Err(RecvTimeoutError::Disconnected) => return true,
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
