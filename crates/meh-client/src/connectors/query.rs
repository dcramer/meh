use super::state;
use crate::{
    link::BoxFuture,
    query::{Gets, Query, Version},
};
use meh_link::{
    api::{
        Endpoint as _, Index,
        connectors::{ConnectorPage, GetConnector, GetOffers, Offers},
        tools::GetConnectorTools,
    },
    client::ClientError,
    shared::{ProjectScope, ToolOwner},
};

pub fn page_of(index: &Index, connector: ToolOwner) -> Option<GetConnector> {
    let has_a_page = state(index, connector).is_some_and(|its| !its.page.is_empty());
    has_a_page.then_some(GetConnector { connector })
}

pub fn tools_of(
    index: &Index,
    connector: ToolOwner,
    page: Option<&ConnectorPage>,
) -> Option<GetConnectorTools> {
    let sum = match connector {
        ToolOwner::Connector(id) => index.connector_tools.get(&id),
        ToolOwner::Extension(_) => page.map(|page| &page.described),
    };
    let has_some = sum.is_some_and(|sum| !sum.is_empty());
    has_some.then_some(GetConnectorTools { connector })
}

#[derive(Clone, Debug, PartialEq)]
pub struct OffersFor(pub ProjectScope);

impl Query for OffersFor {
    type Answer = Offers;

    const NAME: &'static str = GetOffers::NAME;

    fn key(&self) -> String {
        serde_json::to_string(&self.0).unwrap_or_default()
    }

    fn version(&self, index: &Index) -> Version {
        Version::newest_of(&index.state.connectors)
    }

    fn ask(&self, _: &Index, gets: Gets<Offers>) -> BoxFuture<Result<Offers, ClientError>> {
        let used_in = self.0.clone();
        Box::pin(async move {
            let asks = |look| {
                let used_in = used_in.clone();
                gets.ask(GetOffers { look, used_in })
            };
            gets.so_far(asks(false).await?);
            asks(true).await
        })
    }
}
