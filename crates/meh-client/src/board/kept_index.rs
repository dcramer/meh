use crate::local::{LocalStore, Packed, collections::TheList};
use meh_link::api::Index;

pub(super) fn get(local: &LocalStore) -> Option<(u64, Index)> {
    local.items::<TheList>().get(&()).map(|Packed(kept)| kept)
}

pub(super) fn put(local: &LocalStore, heard_ms: u64, index: &Index) {
    let mut index = index.clone();
    index.threads.retain(|_, listed| listed.summary.seq > 0);
    index.agent_sign_ins.clear();
    local.items::<TheList>().put(&(), Packed((heard_ms, index)));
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
        let local = LocalStore::memory();
        put(&local, 1, &index);
        let (_, kept) = get(&local).expect("it was kept");
        assert!(kept.agent_sign_ins.is_empty());
        assert_eq!(kept.threads.len(), index.threads.len());
    }
}
