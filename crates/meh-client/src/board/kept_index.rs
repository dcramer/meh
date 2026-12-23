use crate::cache::{Cache, Shelf, pack, unpack};
use meh_link::api::Index;

const NAME: &str = "index";
pub(crate) const KEPT_BYTES: u64 = 8 << 20;

pub struct KeptIndex(Shelf);

impl KeptIndex {
    pub fn on(cache: &Cache) -> Self {
        Self(cache.shelf(NAME, KEPT_BYTES))
    }

    pub(super) fn get(&self) -> Option<(u64, Index)> {
        self.0.get(NAME).and_then(|kept| unpack(&kept))
    }

    pub(super) fn put(&self, heard_ms: u64, index: &Index) {
        let mut index = index.clone();
        index.threads.retain(|_, listed| listed.summary.seq > 0);
        index.agent_sign_ins.clear();
        if let Some(packed) = pack(&(heard_ms, index)) {
            self.0.put(NAME, packed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{Mock, Pacing, Scenario};
    use meh_link::api::profiles::{AgentSignIn, AgentSignInIs};
    use meh_proto::{
        id::{DeviceId, ProfileId},
        profile::Harness,
    };

    #[tokio::test]
    async fn a_sign_ins_code_isnt_kept() {
        let mock = Mock::new(Scenario::Typical, Pacing::Instant);
        let link = mock.link(tokio::runtime::Handle::current());
        let mut index = link.index().await.unwrap();
        let its = AgentSignIn {
            run: 7,
            device: DeviceId::made_at(2),
            harness: Harness::IN_MEH[0],
            terminal: None,
            is: AgentSignInIs::Open {
                url: "https://claude.ai/oauth".into(),
                code: Some("K7Q4".into()),
                codes_refused: 0,
            },
        };
        index.agent_sign_ins.insert(ProfileId::made_at(5), its);
        let kept = KeptIndex::on(&Cache::memory());
        kept.put(1, &index);
        let (_, kept) = kept.get().expect("it was kept");
        assert!(kept.agent_sign_ins.is_empty());
        assert_eq!(kept.threads.len(), index.threads.len());
    }
}
