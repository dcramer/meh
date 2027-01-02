use crate::{
    Gateway, Result,
    components::{agents, extensions},
    shared::{access::Caller, api::Routes},
};
use meh_link::api::profiles::SignInToAgent;

pub fn routes() -> Routes {
    Routes::default().on(sign_in_to_agent)
}

async fn sign_in_to_agent(gateway: Gateway, caller: Caller, asked: SignInToAgent) -> Result<u64> {
    agents::sign_in(gateway, caller, asked, extensions::mark_on_a_device).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_harness::{Bench, Laptop, Worker, hello};
    use meh_link::api::{GatewayRequest, Scope, WorkerCommand, WorkerInfo, mcp::Links};
    use meh_proto::{
        extension::{API, InstalledExtension, MIN_PEER_API, Package},
        id::ProfileId,
        profile::Harness,
    };
    use serde_json::json;

    fn an_agent_with_a_sign_in() -> Package {
        let mut package = meh_bundle::package("pi");
        let mut manifest: serde_json::Value = serde_json::from_str(&package.manifest).unwrap();
        let agent = &mut manifest["extensions"]["tools.meh"]["agent"];
        agent["adapter"]["protocol"] = json!(2);
        agent["sign_in"] = json!({
            "at": {"name": "Acme", "hosts": ["acme.dev"], "code": "shown_there"},
            "login_args": ["login"], "logout_args": ["logout"], "home_env": "ACME_HOME",
        });
        package.manifest = manifest.to_string().into();
        package
    }

    #[tokio::test]
    async fn a_device_begins_with_the_mark_of_what_it_was_sent() {
        let bench = Bench::new();
        let gateway = &bench.gateway;
        let _works = tokio::spawn(gateway.clone().works());
        let laptop = Laptop::joins(gateway);
        let mut atlas = Worker::joins(gateway, 2);
        let package = an_agent_with_a_sign_in();
        assert_eq!(package.is_all_known(), Ok(()));
        gateway.keeps("pi", package.clone());
        let harness = Harness::added("pi").unwrap();
        for (at, knows_extensions) in [(1, API), (2, MIN_PEER_API)] {
            let links = Links {
                knows_extensions,
                ..Links::OURS
            };
            atlas.comes_back_as(gateway, links);
            atlas.reports(gateway, hello(WorkerInfo::default(), []));
            let caller = gateway.lets_in(laptop.id, &[Scope::Admin]).unwrap();
            let asked = SignInToAgent {
                profile: ProfileId::made_at(at),
                device: atlas.id,
                harness,
                group: None,
                habitat: None,
            };
            let mut sent = None;
            sign_in_to_agent(gateway.clone(), caller, asked)
                .await
                .unwrap();
            let begins = loop {
                match atlas.next_order().await.what {
                    GatewayRequest::State(order) => {
                        sent = order.state.extensions.get("pi").cloned()
                    }
                    GatewayRequest::Worker(its) => {
                        if let WorkerCommand::BeginAgentSignIn(begins) = its.command {
                            break begins;
                        }
                    }
                    _ => {}
                }
            };
            let has: InstalledExtension = sent.expect("it was told what's on");
            assert_eq!(begins.mark, Some(has.package().unwrap().mark()));
            assert_ne!(
                has.mark,
                package.mark(),
                "no device gets a provider's sign-in"
            );
        }
    }
}
