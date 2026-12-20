use crate::{hub::Status, shell::Shell};
use gpui_kit::*;
use meh_link::{
    api::connectors::{GetOffers, Offer},
    client::ClientError,
    shared::{Connector, For},
};
use meh_proto::id::ConnectorId;
use std::collections::BTreeMap;

type Yours = BTreeMap<ConnectorId, Connector>;

#[derive(Default)]
pub struct Seen {
    known: BTreeMap<For, Vec<Offer>>,
    of: Option<(Yours, For)>,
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

    pub fn known(&self, adds_to: &For) -> &[Offer] {
        self.known.get(adds_to).map_or(&[], Vec::as_slice)
    }
}

impl Shell {
    pub fn look_for_offers_early(&mut self, cx: &mut Context<Self>) {
        let its = &self.fields.connectors;
        if its.offers.known(&its.adds_to).is_empty() {
            self.look_for_offers(cx);
        }
    }

    pub fn look_for_offers(&mut self, cx: &mut Context<Self>) {
        self.fields.connectors.offers.asking = self.ask_for_offers(false, cx);
        self.fields.connectors.offers.looking = self.ask_for_offers(true, cx);
    }

    pub fn learn_offers(&mut self, cx: &mut Context<Self>) {
        if !self.at.offers_connectors() {
            return;
        }
        let yours = &self.hub.read(cx).index.saved().connectors;
        let its = &self.fields.connectors;
        let of = its.offers.of.as_ref();
        if of.is_none_or(|(of, is_for)| of != yours || *is_for != its.adds_to) {
            self.fields.connectors.offers.asking = self.ask_for_offers(false, cx);
        }
    }

    fn ask_for_offers(&mut self, look: bool, cx: &mut Context<Self>) -> Option<Task<()>> {
        let hub = self.hub.read(cx);
        let link = hub.link.clone().filter(|_| hub.status == Status::Online)?;
        let yours = hub.index.saved().connectors.clone();
        let is_for = self.fields.connectors.adds_to.clone();
        self.fields.connectors.offers.of = Some((yours, is_for.clone()));
        let asked = link.ask(GetOffers {
            look,
            is_for: is_for.clone(),
        });
        Some(cx.spawn(async move |shell, cx| {
            let offers = asked.await;
            let _ = shell.update(cx, |shell, cx| {
                let seen = &mut shell.fields.connectors.offers;
                match offers {
                    Ok(offers) => drop(seen.known.insert(is_for, offers.offers)),
                    Err(ClientError::Lost | ClientError::Unreachable { .. }) => seen.of = None,
                    Err(_) => {}
                }
                cx.notify();
            });
        }))
    }
}
