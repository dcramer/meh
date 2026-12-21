use super::state;
use crate::{
    board::Board,
    known::{Seen, Slot, Version},
};
use meh_link::{
    api::{
        connectors::{ConnectorPage, GetConnector, GetOffers, Offers},
        tools::{ConnectorTools, GetConnectorTools},
    },
    shared::{For, Whose},
};
use std::sync::Arc;

fn page(connector: Whose) -> GetConnector {
    GetConnector { connector }
}

fn tools(connector: Whose) -> GetConnectorTools {
    GetConnectorTools { connector }
}

fn offers(is_for: &For, look: bool) -> GetOffers {
    GetOffers {
        look,
        is_for: is_for.clone(),
    }
}

impl Board {
    pub fn wants_connector(&mut self, id: Whose) {
        let state = state(&self.index, id);
        if let Some(version) = state.map(|state| Version::exactly(&state.page)) {
            self.wants(page(id), version);
        }
    }

    pub fn connector(&self, id: Whose) -> Option<Arc<ConnectorPage>> {
        self.seen(&Slot::of(&page(id))).answer
    }

    pub fn wants_connector_tools(&mut self, id: Whose) {
        let sum = match id {
            Whose::Connector(id) => self.index.connector_tools.get(&id).cloned(),
            Whose::Extension(_) => self.connector(id).map(|page| page.described.clone()),
        };
        if let Some(sum) = sum.filter(|sum| !sum.is_empty()) {
            self.wants(tools(id), Version::exactly(sum));
        }
    }

    pub fn connector_tools(&self, id: Whose) -> Option<Arc<ConnectorTools>> {
        self.seen(&Slot::of(&tools(id))).answer
    }

    pub fn checks_connector(&mut self, id: Whose) {
        self.asks_again(&Slot::of(&page(id)));
        self.asks_again(&Slot::of(&tools(id)));
    }

    pub fn looks_for_offers(&mut self, is_for: &For) {
        for look in [false, true] {
            self.asks_again(&Slot::of(&offers(is_for, look)));
        }
        self.wants_offers(is_for);
    }

    pub fn wants_offers(&mut self, is_for: &For) {
        let yours = Version::newest_of(&self.index.saved().connectors);
        self.wants(offers(is_for, false), yours);
        self.wants(offers(is_for, true), Version::newest());
    }

    pub fn offers(&self, is_for: &For) -> Seen<Offers> {
        let [known, found] = [false, true].map(|look| self.seen(&Slot::of(&offers(is_for, look))));
        match found.answer.is_some() && found.at_ms >= known.at_ms {
            true => found,
            false => known,
        }
    }
}
