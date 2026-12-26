use super::{Page, Server, ServerTarget, app_resource_uri};
use crate::outpost::Outpost;
use meh_cards::said::{self, CARD, Said};
use meh_link::seen;
use meh_proto::{
    cards::Kind,
    content::{Block, Card, Data, Drawn, File},
    event::EventKind,
    id::ThreadId,
};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

const READ_WITHIN: Duration = Duration::from_secs(60);
const NOTHING_TO_DRAW: &str = "it has no file, and its tool names no page";

pub struct Shows {
    page: Option<String>,
    card: Option<Result<Said, String>>,
}

pub enum NotShown {
    Page(String),
    Card(String),
}

pub struct From<'a> {
    pub outpost: &'a Outpost,
    pub thread: ThreadId,
    pub at: &'a ServerTarget,
    pub server: &'a Server,
}

struct Read {
    card: Card,
    file: Option<Drawn>,
    note: Option<String>,
}

impl Shows {
    pub fn of(tool: &Value, result: &Value) -> Option<Self> {
        let page = app_resource_uri(tool).map(str::to_owned);
        let card = Said::in_result(result);
        (page.is_some() || card.is_some()).then_some(Self { page, card })
    }
}

pub fn is_for_the_agent(result: &mut Value, shows: bool) {
    let said_something = result["content"]
        .as_array()
        .is_some_and(|all| !all.is_empty());
    let Some(all) = result.as_object_mut() else {
        return;
    };
    if !shows {
        if let Some(meta) = all.get_mut("_meta").and_then(Value::as_object_mut) {
            meta.remove(CARD);
        }
        return;
    }
    all.remove("_meta");
    if said_something {
        all.remove("structuredContent");
    }
}

pub fn tells(result: &mut Value, note: &str) {
    let line = json!({"type": "text", "text": note});
    match result["content"].as_array_mut() {
        Some(all) => all.push(line),
        None => result["content"] = json!([line]),
    }
}

impl From<'_> {
    pub async fn shown(
        &self,
        shows: Shows,
        params: &Value,
        result: Value,
    ) -> Result<(EventKind, Option<String>), NotShown> {
        let Shows { page, card } = shows;
        let until = Instant::now() + READ_WITHIN;
        let has_card = card.is_some();
        let page = match page {
            Some(uri) => {
                let page = self
                    .server
                    .load_page(self.outpost, self.thread, self.at, &uri);
                let page = timeout_at(until, page).await;
                let page = page.unwrap_or_else(|_| Err("reading it took too long".into()));
                let page = page.map_err(|why| match has_card {
                    true => NotShown::Card(format!("its page couldn't be read: {why}")),
                    false => NotShown::Page(why),
                });
                Some((uri, page?))
            }
            None => None,
        };
        let read = match card {
            Some(said) => {
                let read = async { self.read(said?, page.is_some(), until).await };
                Some(read.await.map_err(NotShown::Card)?)
            }
            None => None,
        };
        let (block, note) = match (page, read) {
            (Some((uri, page)), read) => {
                let (card, note) = read.map_or((None, None), |read| {
                    let card = Card {
                        drawn: read.file,
                        ..read.card
                    };
                    (Some(card), read.note)
                });
                (self.app(uri, page, params, result, card), note)
            }
            (None, read) => {
                let none = || NotShown::Card(NOTHING_TO_DRAW.into());
                let Read { card, file, note } = read.ok_or_else(none)?;
                let Drawn { uri, file } = file.ok_or_else(none)?;
                let block = Block::Resource {
                    uri,
                    mime: file.mime,
                    data: file.data,
                    looks: file.looks,
                    card: Some(card.into()),
                };
                (block, note)
            }
        };
        let shown = EventKind::Shown {
            content: vec![block],
            by: self.at.name.clone(),
        };
        Ok((shown, note))
    }

    fn app(
        &self,
        uri: String,
        page: Page,
        params: &Value,
        result: Value,
        card: Option<Card>,
    ) -> Block {
        let Page { html, hosts } = page;
        Block::App {
            server: self.at.name.clone(),
            leads: self.at.route_key.clone(),
            uri,
            html: Data::Text(html),
            domains: hosts.all(),
            hosts: Some(hosts),
            input: params["arguments"].clone(),
            result,
            given: None,
            card: card.map(Box::new),
        }
    }

    async fn read(&self, said: Said, has_page: bool, until: Instant) -> Result<Read, String> {
        if said.file.is_none() && !has_page {
            return Err(NOTHING_TO_DRAW.into());
        }
        let file = match said.file {
            Some(uri) => {
                let its = |answer: &Value| match has_page {
                    true => said::file_for_a_page(answer),
                    false => said::file(&uri, answer),
                };
                let file = self.one("file", &uri, until, its).await?;
                Some(Drawn { uri, file })
            }
            None => None,
        };
        let is_model = |file: &Drawn| Kind::of_type(&file.file.mime) == Kind::Model;
        let waits_for_a_press = has_page || file.as_ref().is_some_and(is_model);
        let preview = match said.preview.filter(|_| waits_for_a_press) {
            Some(uri) => Some(self.one("preview", &uri, until, said::preview).await?),
            None => None,
        };
        let original = match said.original {
            Some(Ok(uri)) => Some(self.one("original", &uri, until, said::original).await),
            Some(Err(why)) => Some(Err(why)),
            None => None,
        };
        let (original, note) = match original {
            Some(Ok(file)) => (Some(file), None),
            Some(Err(why)) => (None, Some(format!("Its card has no original: {why}."))),
            None => (None, None),
        };
        let card = Card {
            name: said.name,
            preview,
            drawn: None,
            original,
        };
        Ok(Read { card, file, note })
    }

    async fn one(
        &self,
        which: &str,
        uri: &str,
        until: Instant,
        its: impl Fn(&Value) -> Result<File, String>,
    ) -> Result<File, String> {
        let asked = self
            .server
            .read_resource(self.outpost, self.thread, self.at, uri);
        let answer = match timeout_at(until, asked).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(why)) => {
                let why = seen::on_one_line(&why.message);
                return Err(format!("its {which} couldn't be read: {why}"));
            }
            Err(_) => return Err(format!("reading its {which} took too long")),
        };
        its(&answer).map_err(|why| format!("its {which} {why}"))
    }
}
