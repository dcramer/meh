use super::*;
use crate::components::extensions::{requests::choose_server_of, view_model::ExtensionViewModel};
use meh_link::api::extensions::{ChooseServer, ReadAccount, view_model::ChosenServer};

const ACME: &str = "own:acme";
const OURS: &str = "dibs.example.org";

fn hostable(about: &str) -> Package {
    let account = json!({
        "authorize": "https://acme.dev/authorize", "token": "https://acme.dev/token",
        "client": "c1", "hosts": {"acme.dev": "Bearer"},
    });
    let ours = json!({
        "api": API, "name": "Acme", "self_hostable": true, "opt_in": true,
        "account": account, "page": {"of": "account"},
    });
    let all = json!({"name": "acme", "description": about, "extensions": {"tools.meh": ours}});
    let mut package = Package::new(all.to_string(), "export default {};");
    let server = json!({"type": "http", "url": "https://acme.dev/mcp"});
    let servers = json!({"mcpServers": {"acme": server}}).to_string();
    package.files.insert("mcp.json".to_owned(), servers.into());
    package
}

struct Hosted {
    acme: Acme,
    bench: Bench,
}

impl Hosted {
    async fn added() -> Self {
        let (acme, bench) = Acme::opens().await;
        acme.removes();
        let its = Self { acme, bench };
        its.offers(hostable("A toy"));
        its.adds().await;
        its
    }

    fn offers(&self, package: Package) {
        let offered = vec![Offer::of(package).unwrap()];
        let mut core = self.acme.gateway.core();
        let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.change(|state: &mut State| {
                state.offered = offered;
                state.shipped.clear();
            });
            Ok(())
        });
        saved.unwrap();
        follow(&mut core.view());
    }

    async fn adds(&self) {
        self.adds_the(ACME).await;
    }

    async fn adds_the(&self, extension: &str) {
        let gateway = self.acme.gateway.clone();
        let offers = get_offers(
            gateway.clone(),
            self.acme.caller(),
            GetOfferedExtensions::OURS,
        );
        let mark = offers.await.unwrap().offers.remove(0).mark;
        let extension = extension.to_owned();
        let from = ExtensionFrom::Offer { extension, mark };
        let agrees_to = None;
        let asked = AddExtension { from, agrees_to };
        let added = add_extension(gateway, self.acme.caller(), asked).await;
        added.unwrap();
    }

    async fn chooses(&self, host: Option<&str>) -> Result<()> {
        let asked = ChooseServer {
            extension: self.acme.id,
            installation: self.kept().installation,
            instead_of: None,
            host: host.map(str::to_owned),
        };
        choose_server_of(self.acme.gateway.clone(), self.acme.caller(), asked).await
    }

    fn came_with(&self, release: &str) {
        let mut core = self.acme.gateway.core();
        let saved = core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.edit(|state| {
                state.extensions.get_mut(ACME).unwrap().release = Some(release.to_owned());
                Ok(())
            })
        });
        saved.unwrap();
    }

    fn kept(&self) -> InstalledExtension {
        self.acme.gateway.index().state.extensions[ACME].clone()
    }

    fn hosts(&self) -> [String; 2] {
        let kept = self.kept();
        let service = kept.service.as_ref().unwrap().host().to_owned();
        [kept.account().unwrap().signs_in_at().to_owned(), service]
    }

    fn shown(&self) -> Option<ChosenServer> {
        let caller = self.acme.caller();
        let mut core = self.acme.gateway.core();
        let model = ExtensionViewModel::for_one(&core.view(), &caller, ACME);
        model.page(self.acme.id).unwrap().server
    }

    fn is_signed_in(&self) -> bool {
        let state = self.acme.gateway.index().state;
        state.is_signed_in(self.acme.id)
    }
}

#[tokio::test]
async fn another_server_ends_the_sign_in_and_is_used_for_everything() {
    let its = Hosted::added().await;
    its.acme.signs_in().await;
    assert!(its.is_signed_in());
    let installation = its.kept().installation;
    its.chooses(Some("acme.dev")).await.unwrap();
    assert!(its.is_signed_in(), "it's the one it had");
    for host in [
        "localhost",
        "10.0.0.1",
        "acme.dev:8443",
        "http://a.dev",
        "a.dev/mcp",
    ] {
        assert!(its.chooses(Some(host)).await.is_err(), "{host}");
    }
    assert!(its.is_signed_in());

    its.chooses(Some("https://Dibs.example.org/"))
        .await
        .unwrap();
    assert!(!its.is_signed_in());
    assert_eq!(its.hosts(), [OURS, OURS]);
    assert_eq!(its.kept().installation, installation);
    let shown = ChosenServer {
        host: OURS.to_owned(),
        usual: "acme.dev".to_owned(),
        signs_in: true,
    };
    assert_eq!(its.shown(), Some(shown));
    let started = its.acme.opens_the_sign_in_of(its.acme.id).await;
    assert_eq!(started.host_str(), Some(OURS));

    let again = its.bench.opened_again().index().state;
    assert_eq!(again.extensions[ACME], its.kept());
    its.chooses(None).await.unwrap();
    assert_eq!(its.hosts(), ["acme.dev", "acme.dev"]);
    assert_eq!(its.kept().chosen_host, None);
    its.acme.signs_in().await;
    assert!(its.is_signed_in());
}

#[tokio::test]
async fn a_sign_in_that_began_before_never_ends_up_at_another_server() {
    let its = Hosted::added().await;
    let url = its.acme.opens_the_sign_in_of(its.acme.id).await;
    its.chooses(Some(OURS)).await.unwrap();
    its.chooses(None).await.unwrap();
    assert!(its.acme.finishes(&url).await.is_err());
    assert!(!its.is_signed_in());
}

#[tokio::test]
async fn an_update_keeps_the_server_and_removing_it_doesnt() {
    let its = Hosted::added().await;
    its.chooses(Some(OURS)).await.unwrap();
    its.came_with(OLD);
    let had = its.kept().mark;
    let is_due = || {
        let mut core = its.acme.gateway.core();
        let view = core.view();
        !updating::due(view.mine(), &view.index().state).is_empty()
    };
    assert!(!is_due(), "it's the same one, at another host");
    let works = tokio::spawn(its.acme.gateway.clone().works());
    its.offers(hostable("A better toy"));
    let is_newer = |mark: &String| *mark != had;
    meh_testing::until(async || its.kept().mark, is_newer).await;
    works.abort();
    assert_eq!(its.hosts(), [OURS, OURS]);
    assert_eq!(its.kept().chosen_host.as_deref(), Some(OURS));
    assert!(!is_due());

    its.acme.removes();
    its.adds().await;
    assert_eq!(its.hosts(), ["acme.dev", "acme.dev"]);
    assert_eq!(its.kept().chosen_host, None);
}

#[tokio::test]
async fn its_page_reads_below_its_server_and_an_older_app_sees_the_same_host() {
    let its = Hosted::added().await;
    its.acme.signs_in().await;
    its.acme
        .says("https://acme.dev/mcp/boards", 200, None, json!({"a": 1}));
    let reads = |url: &str| {
        let asked = ReadAccount {
            extension: its.acme.id,
            drawn_for: its.acme.drawn_for(),
            url: url.to_owned(),
            most_requests: 1,
            within_ms: 5000,
            max_pages: None,
        };
        crate::shared::account::read(&its.acme.gateway, asked)
    };
    let read = reads("https://acme.dev/mcp/boards").await.unwrap();
    assert_eq!(read.json, json!({"a": 1}));
    let refused = reads("https://acme.dev/mcp").await.unwrap().failed.unwrap();
    assert!(refused.contains("only for its server's tools"), "{refused}");

    its.chooses(Some(OURS)).await.unwrap();
    let mut core = its.acme.gateway.core();
    let mut state = core.view().index().state.clone();
    as_known_to_a_client(&core.view(), &mut state, 20);
    let kept = &state.extensions[ACME];
    assert_eq!(kept.account().unwrap().signs_in_at(), OURS);
    assert!(kept.is_known_to(20));
}

#[tokio::test]
async fn it_starts_in_no_project_until_you_choose_one() {
    let its = Hosted::added().await;
    let shop = ProjectId::made_at(1);
    let gateway = &its.acme.gateway;
    gateway.set(project(shop, "shop")).unwrap();
    assert!(!gateway.index().state.uses(shop, ACME));
    its.chooses(Some(OURS)).await.unwrap();
    assert!(!gateway.index().state.uses(shop, ACME));
}

#[tokio::test]
async fn dibs_starts_in_no_project_and_at_its_usual_server_each_time_you_add_it() {
    let its = Hosted::added().await;
    let package = meh_bundle::package("dibs");
    let id: ExtensionId = "own:dibs".parse().unwrap();
    its.offers(package);
    let shop = ProjectId::made_at(1);
    let gateway = &its.acme.gateway;
    gateway.set(project(shop, "shop")).unwrap();
    let extension = || id.to_string();
    for removes in [
        Change::RemoveExtension {
            extension: extension(),
        },
        Change::TurnExtension {
            extension: extension(),
            on: false,
        },
    ] {
        its.adds_the(id.as_str()).await;
        let state = gateway.index().state;
        assert!(state.has_on(id.as_str()));
        assert!(!state.uses(shop, id.as_str()), "after {removes:?}");
        assert_eq!(state.extensions[id.as_str()].chosen_host, None);
        let host = Some(OURS.to_owned());
        let asked = ChooseServer {
            extension: id,
            installation: state.installation(id.as_str()),
            instead_of: None,
            host,
        };
        let chosen = choose_server_of(gateway.clone(), its.acme.caller(), asked).await;
        chosen.unwrap();
        gateway.set(removes).unwrap();
    }
    its.adds_the(id.as_str()).await;
    let state = gateway.index().state;
    assert!(!state.uses(shop, id.as_str()));
    let kept = &state.extensions[id.as_str()];
    assert_eq!(kept.chosen_host, None);
    assert_eq!(kept.service.as_ref().unwrap().host(), "dibs.sentry.dev");
}

#[tokio::test]
async fn another_server_leaves_the_version_you_have() {
    let its = Hosted::added().await;
    its.came_with(OLD);
    its.offers(hostable("A better toy"));
    let about = || {
        let manifest: serde_json::Value = serde_json::from_str(&its.kept().manifest).unwrap();
        manifest["description"].as_str().unwrap().to_owned()
    };
    for host in [Some(OURS), None] {
        its.chooses(host).await.unwrap();
        assert_eq!(about(), "A toy");
        assert_eq!(its.kept().release.as_deref(), Some(OLD));
    }
    assert_eq!(its.hosts(), ["acme.dev", "acme.dev"]);
}

#[tokio::test]
async fn an_update_that_cant_move_to_your_server_leaves_what_you_have() {
    let its = Hosted::added().await;
    its.chooses(Some(OURS)).await.unwrap();
    its.came_with(OLD);
    let had = its.kept();
    let mut elsewhere = hostable("A better toy");
    let server = json!({"type": "http", "url": "https://mcp.acme.dev/mcp"});
    let servers = json!({"mcpServers": {"acme": server}}).to_string();
    let servers = servers.into();
    elsewhere.files.insert("mcp.json".to_owned(), servers);
    its.offers(elsewhere);
    let mut core = its.acme.gateway.core();
    let view = core.view();
    assert!(updating::due(view.mine(), &view.index().state).is_empty());
    drop(core);
    assert_eq!(its.kept(), had);
}

#[tokio::test]
async fn a_server_chosen_for_one_you_removed_doesnt_change_the_one_you_added_since() {
    let its = Hosted::added().await;
    let asked = ChooseServer {
        extension: its.acme.id,
        installation: its.kept().installation,
        instead_of: None,
        host: Some(OURS.to_owned()),
    };
    its.acme.removes();
    its.adds().await;
    let gateway = its.acme.gateway.clone();
    let late = choose_server_of(gateway, its.acme.caller(), asked).await;
    assert!(late.is_err());
    assert_eq!(its.hosts(), ["acme.dev", "acme.dev"]);
}

#[tokio::test]
async fn a_server_chosen_before_someone_else_chose_one_doesnt_take_its_place() {
    let its = Hosted::added().await;
    let asked = |host: &str| ChooseServer {
        extension: its.acme.id,
        installation: its.kept().installation,
        instead_of: Some("acme.dev".to_owned()),
        host: Some(host.to_owned()),
    };
    let chooses = |asked| choose_server_of(its.acme.gateway.clone(), its.acme.caller(), asked);
    let late = asked("late.example.org");
    chooses(asked(OURS)).await.unwrap();
    assert!(chooses(late).await.is_err());
    chooses(asked(OURS)).await.unwrap();
    assert_eq!(its.hosts(), [OURS, OURS]);
}

#[tokio::test]
async fn hosts_only_extension_can_choose_a_server_without_an_account() {
    let (acme, bench) = Acme::opens().await;
    acme.removes();
    let its = Hosted { acme, bench };
    let manifest = json!({
        "name": "acme",
        "description": "Public artifact publisher",
        "extensions": {"tools.meh": {
            "api": meh_proto::extension::API,
            "name": "Share",
            "icon": "globe",
            "self_hostable": true,
            "artifact": {"name": "Share", "icon": "globe"},
            "scopes": {"artifacts": true},
            "hosts": ["acme.dev"],
        }}
    });
    its.offers(Package::new(manifest.to_string(), "export default {};"));
    its.adds().await;
    assert_eq!(
        its.shown(),
        Some(ChosenServer {
            host: "acme.dev".to_owned(),
            usual: "acme.dev".to_owned(),
            signs_in: false,
        })
    );

    its.chooses(Some(OURS)).await.unwrap();
    assert_eq!(its.kept().hosts(), vec![OURS.to_owned()]);
    assert_eq!(
        its.shown(),
        Some(ChosenServer {
            host: OURS.to_owned(),
            usual: "acme.dev".to_owned(),
            signs_in: false,
        })
    );

    its.chooses(None).await.unwrap();
    assert_eq!(its.kept().hosts(), vec!["acme.dev".to_owned()]);
}
