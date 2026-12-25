use meh_client::{
    blocks,
    board::Board,
    conversation::{Came, Conversation, View},
    query::SAYS_LOADING_AFTER,
    said::BlockRef,
    words::sentence,
};
use meh_proto::{
    content::Block,
    event::Event,
    id::ThreadId,
    thing::{At, Kind},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Instant;
use tokio::sync::mpsc::UnboundedReceiver;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Opens {
    pub thread: ThreadId,
    pub thing: At,
}

pub struct Large<V> {
    pub its: Opens,
    pub page: Conversation<V>,
    came: UnboundedReceiver<Came>,
    since: Instant,
    told: Value,
}

impl<V: View> Large<V> {
    pub fn new(
        board: &Board,
        its: Opens,
        known: Option<Event>,
        (mut page, came): (Conversation<V>, UnboundedReceiver<Came>),
    ) -> Option<Self> {
        let link = board.link.as_ref()?;
        page.open_only(link, its.thread, its.at(), known);
        Some(Self {
            its,
            page,
            came,
            since: Instant::now(),
            told: Value::Null,
        })
    }

    pub async fn comes(&mut self) -> Came {
        match self.came.recv().await {
            Some(came) => came,
            None => std::future::pending().await,
        }
    }

    pub fn is(&self, thing: At) -> bool {
        self.its.thing == thing
    }

    pub fn news(&mut self) -> Option<Value> {
        let is_here = self.page.shows_only_one();
        let trouble = self.page.cant_show().map(sentence);
        let is_slow = !is_here && trouble.is_none() && self.since.elapsed() >= SAYS_LOADING_AFTER;
        let now = json!({
            "heard": "thing",
            "thread": self.its.thread,
            "thing": self.its.thing,
            "saves": !self.page.went_with_its_thread() && self.page.only().is_some_and(saves),
            "trouble": trouble,
            "is_loading": is_slow,
        });
        (self.told != now).then(|| {
            self.told.clone_from(&now);
            now
        })
    }
}

fn saves(block: &Block) -> bool {
    let has_its_own = Kind::of(block) == Kind::Picture;
    !has_its_own && blocks::saved(block).is_some()
}

impl Opens {
    pub fn at(self) -> BlockRef {
        let At { seq, index } = self.thing;
        BlockRef { seq, index }
    }
}
