use super::{Page, Server, ServerTarget, app_resource_uri};
use crate::local_device::LocalDevice;
use meh_cards::card_meta::{self, CARD, CardMeta};
use meh_link::text_sanitize;
use meh_proto::{
    cards::Kind,
    content::{Block, Card, Data, Drawn, File},
    event::EventKind,
    id::ThreadId,
};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
const NO_RENDERABLE_CONTENT: &str = "it has no file, and its tool names no page";

pub struct ResultDisplay {
    page: Option<String>,
    card: Option<Result<CardMeta, String>>,
}

pub enum DisplayError {
    Page(String),
    Card(String),
}

pub struct ResultDisplayLoader<'a> {
    pub local_device: &'a LocalDevice,
    pub thread: ThreadId,
    pub target: &'a ServerTarget,
    pub server: &'a Server,
}

struct LoadedCard {
    card: Card,
    file: Option<Drawn>,
    note: Option<String>,
}

impl ResultDisplay {
    pub fn from_result(tool: &Value, result: &Value) -> Option<Self> {
        let page = app_resource_uri(tool).map(str::to_owned);
        let card = CardMeta::in_result(result);
        (page.is_some() || card.is_some()).then_some(Self { page, card })
    }
}

pub fn sanitize_for_agent(result: &mut Value, has_display: bool) {
    let has_content = result["content"]
        .as_array()
        .is_some_and(|items| !items.is_empty());
    let Some(object) = result.as_object_mut() else {
        return;
    };
    if !has_display {
        if let Some(meta) = object.get_mut("_meta").and_then(Value::as_object_mut) {
            meta.remove(CARD);
        }
        return;
    }
    object.remove("_meta");
    if has_content {
        object.remove("structuredContent");
    }
}

pub fn append_note(result: &mut Value, note: &str) {
    let block = json!({"type": "text", "text": note});
    match result["content"].as_array_mut() {
        Some(content) => content.push(block),
        None => result["content"] = json!([block]),
    }
}

impl ResultDisplayLoader<'_> {
    pub async fn load_event(
        &self,
        display: ResultDisplay,
        params: &Value,
        result: Value,
    ) -> Result<(EventKind, Option<String>), DisplayError> {
        let ResultDisplay { page, card } = display;
        let deadline = Instant::now() + FETCH_TIMEOUT;
        let has_card = card.is_some();
        let page = match page {
            Some(uri) => {
                let page = self
                    .server
                    .load_page(self.local_device, self.thread, self.target, &uri);
                let page = timeout_at(deadline, page).await;
                let page = page.unwrap_or_else(|_| Err("reading it took too long".into()));
                let page = page.map_err(|why| match has_card {
                    true => DisplayError::Card(format!("its page couldn't be read: {why}")),
                    false => DisplayError::Page(why),
                });
                Some((uri, page?))
            }
            None => None,
        };
        let loaded = match card {
            Some(said) => {
                let loaded = async { self.load_card(said?, page.is_some(), deadline).await };
                Some(loaded.await.map_err(DisplayError::Card)?)
            }
            None => None,
        };
        let (block, note) = match (page, loaded) {
            (Some((uri, page)), loaded) => {
                let (card, note) = loaded.map_or((None, None), |loaded| {
                    let card = Card {
                        drawn: loaded.file,
                        ..loaded.card
                    };
                    (Some(card), loaded.note)
                });
                (self.build_app_block(uri, page, params, result, card), note)
            }
            (None, loaded) => {
                let missing = || DisplayError::Card(NO_RENDERABLE_CONTENT.into());
                let LoadedCard { card, file, note } = loaded.ok_or_else(missing)?;
                let Drawn { uri, file } = file.ok_or_else(missing)?;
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
            by: self.target.name.clone(),
            title: None,
        };
        Ok((shown, note))
    }

    fn build_app_block(
        &self,
        uri: String,
        page: Page,
        params: &Value,
        result: Value,
        card: Option<Card>,
    ) -> Block {
        let Page { html, hosts } = page;
        Block::App {
            server: self.target.name.clone(),
            leads: self.target.route_key.clone(),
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

    async fn load_card(
        &self,
        said: CardMeta,
        has_page: bool,
        deadline: Instant,
    ) -> Result<LoadedCard, String> {
        if said.file.is_none() && !has_page {
            return Err(NO_RENDERABLE_CONTENT.into());
        }
        let file = match said.file {
            Some(uri) => {
                let parser = |answer: &Value| match has_page {
                    true => card_meta::file_for_a_page(answer),
                    false => card_meta::file(&uri, answer),
                };
                let file = self.fetch_resource("file", &uri, deadline, parser).await?;
                Some(Drawn { uri, file })
            }
            None => None,
        };
        let is_model = |file: &Drawn| Kind::of_type(&file.file.mime) == Kind::Model;
        let needs_preview = has_page || file.as_ref().is_some_and(is_model);
        let preview = match said.preview.filter(|_| needs_preview) {
            Some(uri) => Some(
                self.fetch_resource("preview", &uri, deadline, card_meta::preview)
                    .await?,
            ),
            None => None,
        };
        let original = match said.original {
            Some(Ok(uri)) => Some(
                self.fetch_resource("original", &uri, deadline, card_meta::original)
                    .await,
            ),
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
        Ok(LoadedCard { card, file, note })
    }

    async fn fetch_resource(
        &self,
        which: &str,
        uri: &str,
        deadline: Instant,
        parse: impl Fn(&Value) -> Result<File, String>,
    ) -> Result<File, String> {
        let request = self
            .server
            .read_resource(self.local_device, self.thread, self.target, uri);
        let answer = match timeout_at(deadline, request).await {
            Ok(Ok(answer)) => answer,
            Ok(Err(why)) => {
                let why = text_sanitize::on_one_line(&why.message);
                return Err(format!("its {which} couldn't be read: {why}"));
            }
            Err(_) => return Err(format!("reading its {which} took too long")),
        };
        parse(&answer).map_err(|why| format!("its {which} {why}"))
    }
}
