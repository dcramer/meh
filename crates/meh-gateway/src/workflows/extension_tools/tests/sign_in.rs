use super::*;
use crate::test_harness::{Bench, artifact_worker::ArtifactWorkerHandle};

const LINK: &str = "https://acme.dev/s/tok_signed1234567890123";

fn signed_package() -> Package {
    let package = tool_publisher_package();
    let mut manifest: Value = serde_json::from_str(&package.manifest).unwrap();
    manifest["extensions"]["tools.meh"]["account"] = json!({
        "authorize": "https://acme.dev/authorize", "token": "https://acme.dev/token",
        "client": "c1", "resource": "https://acme.dev", "hosts": {"acme.dev": "Bearer"},
    });
    Package::new(manifest.to_string(), &*package.code)
}

struct Shared {
    acme: Acme,
    thread: ThreadId,
    project: ProjectId,
    artifact: ArtifactId,
    _worker: ArtifactWorkerHandle,
    _bench: Bench,
}

impl Shared {
    async fn opens() -> Self {
        let (acme, bench) = Acme::opens().await;
        let (gateway, device) = (acme.gateway.clone(), acme.gateway.id());
        let worker = ArtifactWorkerHandle::spawn_for_device(gateway, device);
        acme.keeps(signed_package());
        let (thread, project) = (ThreadId::made_at(80), ProjectId::made_at(1));
        seed_project_and_thread(&acme, project, thread, false);
        let artifact = create_artifact(&acme, thread, "Chart", None).await;
        let answer = json!({"token": "tok_signed1234567890123", "url": LINK});
        acme.says("https://acme.dev/api/publish", 201, None, answer);
        Self {
            acme,
            thread,
            project,
            artifact,
            _worker: worker,
            _bench: bench,
        }
    }

    async fn asks_to_publish(&self) -> ConnectorReply {
        let target = ThreadTarget::Project(self.project);
        let args = json!({"artifact_id": self.artifact});
        let (acme, thread) = (&self.acme, self.thread);
        let asked = call_ext_tool(acme, thread, target, "c1", "publish", args);
        asked.await.unwrap()
    }

    async fn is_asked_to_publish(&self) -> PermissionId {
        let ConnectorReply::Permission(answer) = self.asks_to_publish().await else {
            panic!("expected a permission");
        };
        answer.permission.unwrap()
    }

    fn published_with(&self) -> Vec<Option<String>> {
        let asked = self.acme.asked().into_iter();
        let asked = asked.filter(|asked| asked.url.ends_with("/api/publish"));
        asked.map(|asked| asked.authorization).collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_publish_an_agent_asks_for_goes_with_the_persons_sign_in() {
    let shared = Shared::opens().await;
    let ConnectorReply::Mcp(said) = shared.asks_to_publish().await else {
        panic!("nobody is asked before they're signed in");
    };
    let said = said["content"][0]["text"].as_str().unwrap();
    assert!(said.contains("sign in"), "{said}");
    shared.acme.signs_in().await;
    let permission = shared.is_asked_to_publish().await;
    approve_and_wait(&shared.acme, permission).await;
    assert_eq!(
        shared.published_with(),
        [Some("Bearer access-1".to_owned())]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permission_is_over_once_somebody_else_is_signed_in() {
    let shared = Shared::opens().await;
    shared.acme.signs_in().await;
    let permission = shared.is_asked_to_publish().await;
    shared.acme.signs_out().await;
    shared.acme.signs_in().await;
    let gateway = &shared.acme.gateway;
    let prompted = gateway.with(|core| {
        let view = core.view();
        let asked = view.read(|db| one(db, permission)).unwrap().unwrap();
        let action: ExtensionToolAction = serde_json::from_value(asked.values().clone()).unwrap();
        action.prompt(&view).unwrap()
    });
    let Err(Moot::Gone(why)) = prompted else {
        panic!("it was asked for another sign-in");
    };
    assert!(why.contains("sign-in changed"), "{why}");
    assert_eq!(shared.published_with(), []);
}

#[tokio::test(flavor = "multi_thread")]
async fn sharing_offers_to_sign_in_and_then_publishes_with_it() {
    let shared = Shared::opens().await;
    let (acme, artifact) = (&shared.acme, shared.artifact);
    let look = async || {
        let asked = LookAtArtifact {
            artifact,
            extension: acme.id.as_str().to_owned(),
            at: None,
        };
        let looked = look_at_artifact(acme.gateway.clone(), acme.caller(), asked).await;
        let looked = looked.unwrap();
        (looked.from.clone(), json!(looked).to_string())
    };
    let (signed_out, view) = look().await;
    assert!(view.contains(r#""sign_in":true"#) && !view.contains("Publish publicly"));
    assert!(acme.gateway.index().todos.is_empty());
    acme.signs_in().await;
    let (signed_in, view) = look().await;
    assert!(view.contains("Publish publicly") && !view.contains(r#""sign_in":true"#));
    let click = async |from: &str| {
        let click = ClickInArtifact {
            artifact,
            extension: acme.id.as_str().to_owned(),
            at: None,
            click: ClickId::made_at(now_ms()),
            from: from.to_owned(),
            action: json!({"does": "publish", "about": {"include_state": false}}),
            user_activation: true,
        };
        let clicked = click_in_artifact(acme.gateway.clone(), acme.caller(), click).await;
        clicked.unwrap().did
    };
    assert_eq!(click(&signed_out).await, Did::Changed);
    let did = click(&signed_in).await;
    assert!(matches!(did, Did::Done { but: None, .. }), "{did:?}");
    assert_eq!(
        shared.published_with(),
        [Some("Bearer access-1".to_owned())]
    );
}
