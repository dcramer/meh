use crate::{
    changes::{Change, Shown},
    link::{Asked, Link},
    now_ms,
};
use meh_link::{
    api::{ThreadCommand, read_with},
    client::ClientError,
    notification::ForNotifications,
    shared::Op,
};
use meh_proto::id::ThreadId;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const NEWS_FOLLOWS_WITHIN: Duration = Duration::from_secs(5);

pub struct Board {
    pub index: Shown,
    pub link: Option<Link>,
    happens: UnboundedSender<Happened>,
    unread_again: Vec<u64>,
}

pub struct Happened(Answered);

struct Answered {
    change: Change,
    failed: String,
    shown: Option<u64>,
    answer: Result<(), ClientError>,
}

#[derive(Debug, PartialEq)]
pub enum Notice {
    Problem(Problem),
    SettingsAreBack,
}

#[derive(Debug, PartialEq)]
pub struct Problem {
    pub what: String,
    pub why: String,
    pub again: Option<Change>,
}

impl Board {
    pub fn new() -> (Self, UnboundedReceiver<Happened>) {
        let (happens, happened) = unbounded_channel();
        let board = Self {
            index: Shown::default(),
            link: None,
            happens,
            unread_again: vec![],
        };
        (board, happened)
    }

    pub fn gateway_name(&self) -> String {
        let Some(paired) = self.link.as_ref().map(Link::paired) else {
            return "your gateway".into();
        };
        let device = self.index.state.devices.get(&paired.gateway);
        device.map_or_else(|| paired.gateway_name.clone(), |device| device.name.clone())
    }

    pub fn why(&self, error: &ClientError) -> String {
        match error {
            ClientError::Unreachable { .. } | ClientError::Lost => {
                format!("can't reach {}", self.gateway_name())
            }
            error => error.to_string(),
        }
    }

    #[expect(clippy::disallowed_methods, reason = "this is what shows it")]
    pub fn change(&mut self, ops: Vec<Op>) {
        if let Some(link) = self.link.clone() {
            self.show_early(&link, link.change(ops.clone()), Change::Settings(ops));
        }
    }

    #[expect(clippy::disallowed_methods, reason = "this is what shows it")]
    pub fn tell(&mut self, thread: ThreadId, command: ThreadCommand) {
        if let Some(link) = self.link.clone() {
            let asked = link.tell_thread(thread, command.clone());
            self.show_early(&link, asked, Change::Thread { thread, command });
        }
    }

    #[expect(clippy::disallowed_methods, reason = "this is what shows it")]
    pub fn change_notifications(&mut self, change: ForNotifications) {
        if let Some(link) = self.link.clone() {
            let asked = link.change_notifications(change.clone());
            self.show_early(&link, asked, Change::Notifications(change));
        }
    }

    pub fn read(&mut self, thread: ThreadId) -> bool {
        if self.link.is_none() || read_with(&self.index, thread).is_empty() {
            return false;
        }
        let Some(listed) = self.index.threads.get(&thread) else {
            return false;
        };
        let upto = listed.summary.unread.unwrap_or(listed.summary.seq);
        self.tell(thread, ThreadCommand::Read { upto });
        true
    }

    pub fn is_back(&mut self) {
        for number in std::mem::take(&mut self.unread_again) {
            self.index.forget(number);
        }
    }

    fn show_early<T: Send + 'static>(&mut self, link: &Link, asked: Asked<T>, change: Change) {
        let failed = change.didnt_happen(&self.index);
        let shown = self.index.add(change.clone(), now_ms());
        let happens = self.happens.clone();
        link.spawn(async move {
            let answer = asked.await.map(drop);
            if answer.is_ok() && shown.is_some() {
                tokio::time::sleep(NEWS_FOLLOWS_WITHIN).await;
            }
            let _ = happens.send(Happened(Answered {
                change,
                failed,
                shown,
                answer,
            }));
        });
    }

    pub fn happened(&mut self, Happened(answered): Happened) -> Vec<Notice> {
        let Answered {
            change,
            failed,
            shown,
            answer,
        } = answered;
        let is_reading = matches!(
            change,
            Change::Thread {
                command: ThreadCommand::Read { .. },
                ..
            } | Change::Notifications(ForNotifications::Seen)
        );
        if is_reading && answer.is_err() {
            self.unread_again.extend(shown);
            return vec![];
        }
        let was_there = shown.is_some_and(|it| self.index.forget(it));
        if was_there && answer.is_ok() {
            tracing::warn!("a change was made, but no news of it came");
        }
        let is_setting = matches!(change, Change::Settings(_));
        let settings = (was_there && is_setting).then_some(Notice::SettingsAreBack);
        let problem = answer
            .err()
            .filter(|_| was_there || shown.is_none())
            .map(|error| {
                Notice::Problem(Problem {
                    what: failed,
                    why: self.why(&error),
                    again: Some(change),
                })
            });
        settings.into_iter().chain(problem).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar::tests::Bench;
    use base64::{Engine as _, prelude::BASE64_STANDARD};
    use meh_link::{client::Paired, keys::DeviceKey, tls::GatewayCertificate};
    use meh_proto::id::DeviceId;
    use serde_json::json;

    const NOBODY_LISTENS: &str = "https://127.0.0.1:9/";

    fn link() -> Link {
        let certificate = GatewayCertificate::generate().unwrap().fingerprint();
        let key = DeviceKey::generate();
        let paired: Paired = serde_json::from_value(json!({
            "device": DeviceId::made_at(1), "gateway": DeviceId::made_at(2),
            "gateway_key": key.public(), "gateway_name": "atlas",
            "addresses": [NOBODY_LISTENS], "certificate": BASE64_STANDARD.encode(certificate),
        }))
        .unwrap();
        Link::new(paired, key, tokio::runtime::Handle::current()).unwrap()
    }

    fn board(bench: Bench) -> (Board, UnboundedReceiver<Happened>) {
        let (mut board, happened) = Board::new();
        board.index.beneath(|index| *index = bench.index);
        board.link = Some(link());
        (board, happened)
    }

    #[tokio::test]
    async fn what_didnt_get_through_is_put_back_and_can_be_tried_again() {
        let mut bench = Bench::new();
        let thread = bench.thread("Fix the race", |_| {});
        let (mut board, mut happened) = board(bench);
        let command = ThreadCommand::Pin { pinned: true };
        board.tell(thread, command.clone());
        assert!(board.index.threads[&thread].summary.pinned, "it shows");
        let notices = board.happened(happened.recv().await.unwrap());
        assert!(!board.index.threads[&thread].summary.pinned);
        let problem = Problem {
            what: "Couldn't pin “Fix the race”".into(),
            why: "can't reach atlas".into(),
            again: Some(Change::Thread { thread, command }),
        };
        assert_eq!(notices, [Notice::Problem(problem)]);
    }

    #[tokio::test]
    async fn a_setting_that_didnt_get_through_is_put_back() {
        let bench = Bench::new();
        let (mut board, mut happened) = board(bench);
        board.change(vec![Op::AutomaticUpdates { on: false }]);
        assert!(board.index.state.no_updates);
        let notices = board.happened(happened.recv().await.unwrap());
        assert!(!board.index.state.no_updates);
        assert!(matches!(
            &notices[..],
            [Notice::SettingsAreBack, Notice::Problem(_)]
        ));
    }

    #[tokio::test]
    async fn reading_shows_at_once_and_nobody_hears_that_it_failed() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |summary| summary.unread = Some(3));
        let (mut board, mut happened) = board(bench);
        assert!(board.read(thread));
        assert!(!board.read(thread), "it's read");
        assert_eq!(board.happened(happened.recv().await.unwrap()), []);
        assert_eq!(board.index.threads[&thread].summary.unread, None);
        board.is_back();
        assert!(board.read(thread), "it can go again");
    }

    #[tokio::test]
    async fn what_the_news_already_showed_isnt_said_to_have_failed() {
        let mut bench = Bench::new();
        let thread = bench.thread("a", |_| {});
        let (mut board, mut happened) = board(bench);
        board.tell(thread, ThreadCommand::Pin { pinned: true });
        board.index.beneath(|index| {
            index.threads.get_mut(&thread).unwrap().summary.pinned = true;
        });
        assert_eq!(board.happened(happened.recv().await.unwrap()), []);
        assert!(board.index.threads[&thread].summary.pinned);
    }
}
