use crate::{
    hub::Status,
    settings::Page,
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_link::{
    api::connectors::{GetOffers, Offer},
    client::ClientError,
    shared::Connector,
};
use meh_proto::id::ConnectorId;
use std::collections::BTreeMap;

type Yours = BTreeMap<ConnectorId, Connector>;

#[derive(Default)]
pub struct Seen {
    known: Vec<Offer>,
    of: Option<Yours>,
    asking: Option<Task<()>>,
    looking: Option<Task<()>>,
}

impl Seen {
    pub fn start_over(self) -> Self {
        Self {
            known: self.known,
            ..Self::default()
        }
    }

    pub fn known(&self) -> &[Offer] {
        &self.known
    }
}

impl Shell {
    pub fn look_for_offers_early(&mut self, cx: &mut Context<Self>) {
        if self.fields.connectors.offers.known.is_empty() {
            self.look_for_offers(cx);
        }
    }

    pub fn look_for_offers(&mut self, cx: &mut Context<Self>) {
        self.fields.connectors.offers.asking = self.ask_for_offers(false, cx);
        self.fields.connectors.offers.looking = self.ask_for_offers(true, cx);
    }

    pub fn learn_offers(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.at, At::Settings(Page::Connectors) | At::GitHub) {
            return;
        }
        let yours = &self.hub.read(cx).index.state.connectors;
        if self.fields.connectors.offers.of.as_ref() != Some(yours) {
            self.fields.connectors.offers.asking = self.ask_for_offers(false, cx);
        }
    }

    fn ask_for_offers(&mut self, look: bool, cx: &mut Context<Self>) -> Option<Task<()>> {
        let hub = self.hub.read(cx);
        let link = hub.link.clone().filter(|_| hub.status == Status::Online)?;
        self.fields.connectors.offers.of = Some(hub.index.state.connectors.clone());
        let asked = link.ask(GetOffers { look });
        Some(cx.spawn(async move |shell, cx| {
            let offers = asked.await;
            let _ = shell.update(cx, |shell, cx| {
                let seen = &mut shell.fields.connectors.offers;
                match offers {
                    Ok(offers) => seen.known = offers.offers,
                    Err(ClientError::Lost | ClientError::Unreachable { .. }) => seen.of = None,
                    Err(_) => {}
                }
                cx.notify();
            });
        }))
    }
}
