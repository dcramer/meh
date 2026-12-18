use super::Gateway;
use meh_link::{
    api::What,
    search::{Hit, Results, Search},
};
use meh_proto::id::DeviceId;
use std::{collections::BTreeSet, time::Duration};
use tokio::{sync::mpsc, time::timeout};

const SEARCH_LIMIT: Duration = Duration::from_secs(10);

impl Gateway {
    pub fn search(&self, device: Option<DeviceId>, search: &Search) -> mpsc::Receiver<Results> {
        let (out, answers) = mpsc::channel(16);
        for worker in self.workers_with_threads(search) {
            let (gateway, search, out) = (self.clone(), search.clone(), out.clone());
            let asking = async move {
                let results = match gateway.search_on(worker, device, search).await {
                    Ok(hits) => Results::Hits { worker, hits },
                    Err(why) => {
                        tracing::debug!("couldn't search a device: {why}");
                        Results::NoAnswer { worker }
                    }
                };
                let _ = out.send(results).await;
            };
            tokio::spawn(tracing::Instrument::in_current_span(asking));
        }
        answers
    }

    fn workers_with_threads(&self, search: &Search) -> BTreeSet<DeviceId> {
        let core = self.core();
        let threads = core.index.threads.values();
        threads
            .filter(|listed| search.project.is_none_or(|only| only == listed.project))
            .map(|listed| listed.worker)
            .collect()
    }

    async fn search_on(
        &self,
        worker: DeviceId,
        device: Option<DeviceId>,
        search: Search,
    ) -> Result<Vec<Hit>, String> {
        let asked = self.order(worker, device, What::Search { search });
        let asked = timeout(SEARCH_LIMIT, asked).await;
        let found = asked.map_err(|_| "it took too long".to_owned())?;
        let found = found.map_err(|error| error.to_string())?;
        serde_json::from_value(found).map_err(|error| error.to_string())
    }
}
