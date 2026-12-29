mod installing;

use super::{
    super::{
        repositories::{Catalog, look, reading::MOST_EXTENSIONS},
        view_model::approval_digest,
    },
    *,
};
use crate::{
    base::{
        stored_values::{self, ValueKind},
        work::Did,
    },
    components::{
        extensions::{
            requests::{
                add_from_repository, add_repository, get_extension, get_extensions,
                remove_repository,
            },
            trial_prompts,
        },
        skills,
    },
    shared::{access::Asker, repositories},
    test_harness::remote_repository::RemoteRepository,
    workflows::cleanup::tidies_clones,
};
use meh_daemon_common::git_credentials::CredentialHelper;
use meh_link::api::{
    Hidden,
    extensions::{
        AddRepository, ExtensionOn, GetExtension, GetExtensions,
        view_model::{
            Another, Button, ExtensionAction, ExtensionPageView, ExtensionRow, ExtensionsView,
            Repository,
        },
    },
    permissions::Question,
};
use meh_link::shared::{Project, SkillOrigin};
use meh_proto::{
    extension::{Origin, SERVERS},
    id::{DeviceId, ThreadId},
};
use meh_testing::Committed;
use std::time::Duration;

const ITS: &str = "acme/tools";

struct Home {
    bench: Bench,
    repository: RemoteRepository,
}

fn manifest(name: &str, scopes: &Value) -> String {
    let mut ours = json!({"api": API, "name": name.to_uppercase(), "scopes": scopes,
        "panel": {"name": name.to_uppercase(), "icon": "box"}});
    if scopes.get("database") == Some(&json!(true)) {
        ours["page"] = json!({"of": "account"});
        ours["account"] = json!({
            "authorize": "https://acme.dev/a",
            "token": "https://acme.dev/t",
            "client": "1",
            "hosts": {"acme.dev": "Bearer"},
        });
    }
    json!({"name": name, "description": format!("For {name}"), "extensions": {"tools.meh": ours}})
        .to_string()
}

fn code(says: &str) -> String {
    format!("export default extension({{ panel: {{ render: () => ui.nothing(\"{says}\") }} }});")
}

struct Folder(Vec<(String, String)>);

impl Folder {
    fn new() -> Self {
        Self(vec![])
    }

    fn file(mut self, path: &str, text: &str) -> Self {
        self.0.push((path.to_owned(), text.to_owned()));
        self
    }

    fn panel(self, name: &str, says: &str) -> Self {
        self.asking(name, says, &json!({}))
    }

    fn asking(self, name: &str, says: &str, scopes: &Value) -> Self {
        self.file(
            &format!("extensions/{name}/plugin.json"),
            &manifest(name, scopes),
        )
        .file(&format!("extensions/{name}/tools.meh/main.ts"), &code(says))
    }

    fn program(self, name: &str, says: &str) -> Self {
        let server = json!({"command": "node", "args": ["${PLUGIN_ROOT}/server.mjs"]});
        let servers = json!({"mcpServers": {name: server}}).to_string();
        self.panel(name, "same")
            .file(&format!("extensions/{name}/mcp.json"), &servers)
            .file(
                &format!("extensions/{name}/server.mjs"),
                "import './lib/a.mjs'",
            )
            .file(&format!("extensions/{name}/lib/a.mjs"), says)
    }

    fn skill(self, name: &str) -> Self {
        let sheet = format!("---\nname: {name}\ndescription: For {name}\n---\n");
        self.file(&format!("skills/{name}/SKILL.md"), &sheet)
    }
}

impl Home {
    async fn new() -> Self {
        let (repository, at) = RemoteRepository::starts(7, "Acme/tools").await;
        let bench = Bench::with_github(&at);
        let home = Self { bench, repository };
        let mut core = home.gateway().core();
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            step.change(|state: &mut State| {
                state.offered.clear();
                state.shipped.clear();
            });
            Ok(())
        })
        .unwrap();
        drop(core);
        home
    }

    fn changes(&self, change: impl FnOnce(&mut crate::Step) -> Result<()>) {
        let mut core = self.gateway().core();
        core.save(While::ItsTheGateway, Keep::ForSure, change)
            .unwrap();
    }

    async fn with(folder: Folder) -> Self {
        let home = Self::new().await;
        home.adds_the_repository();
        home.pushes(folder).await;
        home
    }

    fn gateway(&self) -> &Gateway {
        &self.bench.gateway
    }

    fn adds_the_repository(&self) {
        let repository = ITS.to_owned();
        self.gateway().set(AddRepository { repository }).unwrap();
    }

    fn commits(&self, folder: &Folder) {
        let files = folder.0.iter();
        let files = files.map(|(path, text)| Committed::File(path, text));
        self.repository.commits(&files.collect::<Vec<_>>());
    }

    async fn pushes(&self, folder: Folder) {
        self.commits(&folder);
        self.looks().await.unwrap();
    }

    async fn tries_skills(&self) -> Did {
        let from = SkillOrigin::Repository(ITS.to_owned());
        skills::look(self.gateway().clone(), from.to_string()).await
    }

    async fn looks_for_skills(&self) {
        self.tries_skills().await.unwrap();
    }

    async fn looks(&self) -> std::result::Result<(), String> {
        let looked = look(self.gateway().clone(), ITS.to_owned()).await;
        self.updates();
        looked.map(drop).map_err(|failed| failed.why.words)
    }

    fn gives_credentials(&self) {
        let config = self.gateway().folder().join("gitconfig");
        let helper = "helper = \"!f() { echo username=dana; echo password=1; }; f\"";
        std::fs::write(&config, format!("[credential]\n{helper}\n")).unwrap();
        self.repository.is_only_readable_with(&[("dana", "1")]);
        let helper = CredentialHelper::with_config(&config, Duration::from_secs(10));
        let mut core = self.gateway().core();
        core.view().github().use_credential_helper(helper);
    }

    fn updates(&self) {
        let mut core = self.gateway().core();
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let due = updating::due(step.mine(), step.settings());
            due.iter()
                .try_for_each(|offer| storage::keep_offered(step, offer))
        })
        .unwrap();
    }

    fn caller(&self) -> Caller {
        let gateway = self.gateway();
        gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap()
    }

    async fn list(&self) -> ExtensionsView {
        let gateway = self.gateway().clone();
        get_extensions(gateway, self.caller(), GetExtensions {})
            .await
            .unwrap()
    }

    async fn page(&self, extension: &str) -> ExtensionPageView {
        let extension = extension.parse().unwrap();
        let gateway = self.gateway().clone();
        get_extension(gateway, self.caller(), GetExtension { extension })
            .await
            .unwrap()
    }

    async fn to_add(&self) -> Vec<ExtensionRow> {
        let mut sections = self.list().await.sections.into_iter();
        let its = sections.find(|its| its.title == "More to add");
        its.map_or_else(Vec::new, |its| its.rows)
    }

    async fn button(&self, name: &str) -> Button {
        let rows = self.to_add().await;
        let row = rows.into_iter().find(|row| row.name == name);
        row.unwrap().button.unwrap()
    }

    async fn presses(&self, button: &Button) -> Result<Option<Another>> {
        let ExtensionAction::AddsFromRepository(asked) = button.does.clone() else {
            panic!("{button:?}")
        };
        add_from_repository(self.gateway().clone(), self.caller(), asked).await
    }

    async fn adds(&self, name: &str) {
        let button = self.button(name).await;
        assert_eq!(self.presses(&button).await.unwrap(), None);
    }

    fn kept(&self, extension: &str) -> Option<InstalledExtension> {
        let state = self.gateway().index().state;
        let kept = state.extensions.get(extension).cloned();
        kept.filter(|_| state.has_on(extension))
    }

    fn mark(&self, extension: &str) -> String {
        self.kept(extension).unwrap().mark
    }

    async fn repositories(&self) -> Vec<Repository> {
        self.list().await.repositories
    }

    async fn removes_the_repository(&self) -> (Question, Result<()>) {
        let row = self.repositories().await.remove(0);
        let button = row.remove.unwrap();
        let ExtensionAction::RemovesRepository(asked) = button.does else {
            panic!("{:?}", button.does)
        };
        let removed = remove_repository(self.gateway().clone(), self.caller(), asked).await;
        (button.asks.unwrap(), removed)
    }
}

fn names(rows: &[ExtensionRow]) -> Vec<&str> {
    rows.iter().map(|row| &*row.name).collect()
}

#[tokio::test]
async fn whats_in_a_repository_is_listed_and_nothing_is_on() {
    let unusable = json!({"name": "later", "extensions": {"tools.meh": {"api": 999, "name": "L", "icon": "rocket"}}});
    let home = Home::with(
        Folder::new()
            .panel("toy", "1")
            .panel("box", "1")
            .skill("ship")
            .file("extensions/later/plugin.json", &unusable.to_string())
            .file("extensions/plugin/plugin.json", "{\"name\": \"plugin\"}")
            .file(
                "extensions/deep/er/plugin.json",
                &manifest("deep", &json!({})),
            )
            .file("elsewhere/plugin.json", &manifest("elsewhere", &json!({}))),
    )
    .await;
    let rows = home.to_add().await;
    assert_eq!(names(&rows), ["BOX", "L", "TOY"]);
    let from = rows.iter().map(|row| row.repository.as_deref());
    assert!(from.into_iter().all(|its| its == Some("Acme/tools")));
    assert_eq!(rows[1].icon, "rocket");
    assert_eq!(
        rows[1].says.as_ref().unwrap().words,
        "Update meh to use this"
    );
    assert!(rows[1].button.is_none());
    let state = home.gateway().index().state;
    assert!(!state.extensions.contains_key(TOY));
    assert!(state.skills.contains_key(ITS), "it has a skill");
    let its = home.repositories().await.remove(0);
    assert_eq!((&*its.name, &its.says), ("Acme/tools", &None));
    assert!(its.about.starts_with("3 extensions"), "{}", its.about);

    let removes = Change::RemoveSkills {
        repository: ITS.to_owned(),
    };
    home.gateway().set(removes).unwrap();
    home.pushes(Folder::new().panel("toy", "2").skill("ship"))
        .await;
    assert!(!home.gateway().index().state.skills.contains_key(ITS));
    assert_eq!(names(&home.to_add().await), ["TOY"]);
}

#[tokio::test]
async fn a_whole_repository_can_be_one_and_several_of_a_name_are_none() {
    let whole = Folder::new()
        .file("plugin.json", &manifest("toy", &json!({})))
        .file("tools.meh/main.ts", &code("1"))
        .panel("box", "1");
    let home = Home::with(whole).await;
    assert_eq!(names(&home.to_add().await), ["TOY"]);
    let twice = Folder::new()
        .panel("toy", "1")
        .file("extensions/other/plugin.json", &manifest("toy", &json!({})))
        .file("extensions/other/tools.meh/main.ts", &code("2"));
    home.pushes(twice).await;
    let rows = home.to_add().await;
    assert_eq!(rows.len(), 2);
    for row in rows {
        assert!(row.button.is_none());
        assert!(row.says.unwrap().words.contains("several called toy"));
    }
}

#[tokio::test]
async fn a_repository_you_have_for_skills_lists_its_extensions_too() {
    let home = Home::new().await;
    let adds = Change::AddSkills {
        repository: ITS.to_owned(),
        group: None,
    };
    home.gateway().set(adds).unwrap();
    home.pushes(Folder::new().panel("toy", "1").skill("ship"))
        .await;
    home.adds("TOY").await;
    let removes = Change::RemoveSkills {
        repository: ITS.to_owned(),
    };
    home.gateway().set(removes).unwrap();
    home.pushes(Folder::new().panel("toy", "2")).await;
    let state = home.gateway().index().state;
    assert!(state.has_on(TOY) && !state.skills.contains_key(ITS));
    let source = home.kept(TOY).unwrap().source.unwrap();
    assert_eq!(
        source.commit,
        home.repository.there().commit,
        "it's updated"
    );
}

#[tokio::test]
async fn skills_that_had_no_room_are_listed_once_there_is_some() {
    let home = Home::new().await;
    let filled = home.bench.edits(|state| {
        for one in 0..500 {
            let name = format!("acme/skills-{one}");
            state.skills.insert(name, Default::default());
        }
    });
    filled.unwrap();
    home.adds_the_repository();
    let has_them = || home.gateway().index().state.skills.contains_key(ITS);
    home.pushes(Folder::new().panel("toy", "1").skill("ship"))
        .await;
    assert!(!has_them());
    home.bench
        .edits(|state| drop(state.skills.remove("acme/skills-1")))
        .unwrap();
    home.pushes(Folder::new().panel("toy", "2").skill("ship"))
        .await;
    assert!(has_them());
}

#[tokio::test]
async fn a_push_changes_only_the_one_it_changed_and_a_program_waits() {
    let first = Folder::new().panel("box", "1").program("toy", "1");
    let home = Home::with(first).await;
    let button = home.button("TOY").await;
    let asks = button.asks.as_ref().unwrap();
    assert_eq!(asks.extensions[0].runs.as_deref(), Some("node server.mjs"));
    let source = asks.source.as_ref().unwrap();
    assert!(source.words.starts_with("Acme/tools at "));
    home.adds("TOY").await;
    home.adds("BOX").await;
    let (toy, its_box) = (home.mark(TOY), home.mark("own:box"));

    home.pushes(Folder::new().panel("box", "2").program("toy", "1"))
        .await;
    assert_eq!(home.mark(TOY), toy);
    let newer = home.mark("own:box");
    assert_ne!(
        newer, its_box,
        "it asks for nothing, so it's updated by itself"
    );

    home.pushes(Folder::new().panel("box", "2").program("toy", "2"))
        .await;
    assert_eq!((home.mark(TOY), home.mark("own:box")), (toy.clone(), newer));
    let mut page = home.page(TOY).await;
    assert_eq!(page.source.as_ref(), Some(source));
    assert_eq!(page.runs.as_deref(), Some("node server.mjs"));
    assert!(page.may.as_ref().unwrap().iter().any(|it| it.is_program));
    let review = page.buttons.remove(0);
    let remove = page.buttons[0].asks.as_ref().unwrap();
    assert_eq!(remove.source, page.source);
    assert!(!remove.text.contains("for good"));
    assert!(remove.text.contains("notes"));
    assert_eq!(remove.extensions[0].runs, page.runs);
    assert!(review.notice.is_some());
    let list = home.list().await;
    assert_eq!(list.row(TOY).unwrap().button.as_ref(), Some(&review));
    assert_eq!(review.label, "Review");
    let changes = review.asks.as_ref().unwrap().source.as_ref().unwrap();
    assert!(changes.url.contains("/compare/"), "{}", changes.url);
    assert_eq!(changes.repository, "Acme/tools");
    assert!(changes.detail.starts_with("1 file changed, now at commit "));
    assert!(changes.url.ends_with(&home.repository.there().commit));

    home.pushes(Folder::new().panel("box", "2").program("toy", "3"))
        .await;
    let another = home.presses(&review).await.unwrap().unwrap();
    assert_eq!(home.mark(TOY), toy, "that isn't what was shown");
    assert_eq!(home.presses(&another.now).await.unwrap(), None);
    assert_ne!(home.mark(TOY), toy);
    let package = home.gateway().with(|core| {
        let mark = core.view().index().state.extensions[TOY].mark.clone();
        core.view().read(|db| store::package(db, &mark)).unwrap()
    });
    assert_eq!(&*package.unwrap().files["lib/a.mjs"], "3");
}

#[tokio::test]
async fn a_device_that_cant_bring_a_whole_folder_has_it_off_and_an_older_one_as_before() {
    let folder = Folder::new().program("toy", "1").program("box", "1");
    let older = manifest("box", &json!({})).replace(&format!("\"api\":{API}"), "\"api\":17");
    let mut folder = folder.file("extensions/box/plugin.json", &older);
    let large = "x".repeat(Package::LARGEST_SENT_WHOLE);
    folder = folder.file("extensions/toy/lib/large.txt", &large);
    let home = Home::with(folder).await;
    home.adds("TOY").await;
    home.adds("BOX").await;
    let given = |knows: u32| {
        let gateway = home.gateway();
        let state = gateway.index().state;
        let mut state = with_files(&gateway.core().view(), state);
        without_newer(&mut state, knows);
        state
    };
    let (now, before) = (given(API), given(17));
    assert!(now.has_on(TOY) && now.has_on("own:box"));
    let toy = now.extensions[TOY].package().unwrap();
    assert_eq!(toy.files.keys().collect::<Vec<_>>(), [SERVERS]);
    assert_eq!(toy.mark(), home.mark(TOY));
    assert!(!before.has_on(TOY) && before.has_on("own:box"));
    let its_box = before.extensions["own:box"].package().unwrap();
    let files: Vec<_> = its_box.files.keys().map(String::as_str).collect();
    assert_eq!(files, [SERVERS, "server.mjs"]);
    let files = home.gateway().own_extension(&home.mark(TOY)).await.unwrap();
    let whole: Package = serde_json::from_slice(&files).unwrap();
    assert_eq!((whole.mark(), whole.files.len()), (home.mark(TOY), 4));
    let mut worker = Worker::joins(home.gateway(), 9);
    let says_hello = |worker: &Worker| {
        worker.reports(home.gateway(), hello(WorkerInfo::default(), []));
    };
    let shown_there = |id: &str, on: DeviceId| {
        let index = home.gateway().index();
        index.extension(id).on[&on].is.clone()
    };
    let older = Links {
        knows_extensions: 17,
        ..Links::OURS
    };
    worker.comes_back_as(home.gateway(), older);
    says_hello(&worker);
    let why = "Update meh there".to_owned();
    assert_eq!(shown_there(TOY, worker.id), ExtensionOn::CantRun { why });
    assert_eq!(shown_there("own:box", worker.id), ExtensionOn::READY);
    worker.comes_back(home.gateway());
    says_hello(&worker);
    assert_eq!(shown_there(TOY, worker.id), ExtensionOn::READY);
    let gone = home.gateway().own_extension("0f").await;
    assert!(gone.is_err());
}

#[tokio::test]
async fn one_that_may_say_something_or_wants_more_waits_for_a_review() {
    for (first, then) in [
        (json!({"say": true}), json!({"say": true})),
        (json!({}), json!({"changes": true})),
    ] {
        let home = Home::with(Folder::new().asking("toy", "1", &first)).await;
        home.adds("TOY").await;
        let mark = home.mark(TOY);
        home.pushes(Folder::new().asking("toy", "2", &then)).await;
        assert_eq!(home.mark(TOY), mark);
        let review = home.page(TOY).await.buttons.remove(0);
        assert_eq!(home.presses(&review).await.unwrap(), None);
        assert_ne!(home.mark(TOY), mark);
    }
}

#[tokio::test]
async fn with_updates_off_everything_waits() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    home.adds("TOY").await;
    let mark = home.mark(TOY);
    let turns = |on| home.gateway().set(Change::AutomaticUpdates { on }).unwrap();
    turns(false);
    home.pushes(Folder::new().panel("toy", "2")).await;
    assert_eq!(home.mark(TOY), mark);
    let update = home.page(TOY).await.buttons.remove(0);
    assert_eq!((&*update.label, &update.asks), ("Update", &None));
    turns(true);
    home.updates();
    assert_ne!(home.mark(TOY), mark);
}

#[tokio::test]
async fn one_thats_off_is_offered_as_its_repository_has_it_now() {
    let home = Home::with(Folder::new().program("toy", "1")).await;
    home.adds("TOY").await;
    let old = home.mark(TOY);
    let turns_off = || Change::TurnExtension {
        extension: TOY.to_owned(),
        on: false,
    };
    home.gateway().set(turns_off()).unwrap();
    assert_eq!(names(&home.to_add().await), ["TOY"]);
    home.adds("TOY").await;
    assert_eq!(home.mark(TOY), old);

    home.gateway().set(turns_off()).unwrap();
    let before = home.button("TOY").await;
    home.pushes(Folder::new().program("toy", "2")).await;
    assert_eq!(names(&home.to_add().await), ["TOY"]);
    let another = home.presses(&before).await.unwrap().unwrap();
    assert_eq!(home.presses(&another.now).await.unwrap(), None);
    assert_ne!(home.mark(TOY), old);

    home.gateway().set(turns_off()).unwrap();
    home.pushes(Folder::new().panel("box", "1")).await;
    assert_eq!(names(&home.to_add().await), ["BOX"]);
}

#[tokio::test]
async fn one_thats_off_from_a_repository_isnt_offered_but_mehs_own_is() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    home.adds("TOY").await;
    let old = home.mark(TOY);
    let turns_off = Change::TurnExtension {
        extension: TOY.to_owned(),
        on: false,
    };
    home.gateway().set(turns_off).unwrap();
    let offers = async || {
        let gateway = home.gateway().clone();
        let offers = get_offers(gateway, home.caller(), GetOfferedExtensions::OURS).await;
        let its = offers.unwrap().offers.into_iter();
        let its = its.filter(|its| its.extension == TOY);
        its.map(|its| (its.mark, its.yours)).collect::<Vec<_>>()
    };
    let adds = async |agrees_to: Option<String>| {
        let from = ExtensionFrom::Offer {
            extension: TOY.to_owned(),
            mark: old.clone(),
        };
        let asked = AddExtension { from, agrees_to };
        add_extension(home.gateway().clone(), home.caller(), asked).await
    };
    assert_eq!(offers().await, []);
    let why = adds(None).await.unwrap_err().to_string();
    assert!(why.contains("isn't offered any more"), "{why}");
    assert_eq!(home.kept(TOY), None);

    let ours = Package::new(manifest("toy", &json!({})), code("1"));
    let offer = Offer::of(ours).unwrap();
    assert_eq!(offer.mark, old);
    home.changes(|step| {
        step.change(|state: &mut State| state.offered = vec![offer]);
        Ok(())
    });
    assert_eq!(offers().await, [(old.clone(), Yours::Nothing)]);
    let why = adds(None).await.unwrap_err().to_string();
    assert!(why.contains("another one with that name"), "{why}");
    let agreed = approval_digest(&home.gateway().index().state, TOY, &old);
    assert_eq!(adds(Some(agreed)).await.unwrap(), None);
    assert_eq!(home.kept(TOY).unwrap().source, None);
}

#[tokio::test]
async fn whats_gone_or_unusable_stays_on_and_its_page_says_so() {
    let home = Home::with(Folder::new().panel("toy", "1").panel("box", "1")).await;
    home.adds("TOY").await;
    let mark = home.mark(TOY);
    assert_eq!(home.page(TOY).await.trouble, None);
    home.pushes(Folder::new().panel("box", "1")).await;
    let trouble = home.page(TOY).await.trouble.unwrap();
    assert!(trouble.contains("gone from Acme/tools"), "{trouble}");
    let broken = Folder::new().panel("box", "1");
    home.pushes(broken.file(
        "extensions/toy/plugin.json",
        &manifest("toy", &json!({"no": 1})),
    ))
    .await;
    let trouble = home.page(TOY).await.trouble.unwrap();
    assert!(trouble.contains("can't be used"), "{trouble}");
    assert_eq!(home.mark(TOY), mark);
    home.repository.there().is_gone = true;
    home.looks().await.unwrap_err();
    assert_eq!(home.mark(TOY), mark);
}

#[tokio::test]
async fn a_commit_that_cant_be_used_leaves_everything_at_the_one_before() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let good = home.repository.there().commit.clone();
    let mut too_many = Folder::new().panel("toy", "2");
    for at in 0..=MOST_EXTENSIONS {
        too_many = too_many.panel(&format!("t{at}"), "1");
    }
    home.commits(&too_many);
    home.looks().await.unwrap_err();
    let fetches = home.repository.fetches();
    home.looks().await.unwrap_err();
    assert_eq!(home.repository.fetches(), fetches, "it's read once");
    home.adds("TOY").await;
    let source = home.kept(TOY).unwrap().source.unwrap();
    assert_eq!(source.commit, good);
    home.pushes(Folder::new().panel("toy", "3")).await;
    let source = home.kept(TOY).unwrap().source.unwrap();
    assert_eq!(source.commit, home.repository.there().commit);
}

#[tokio::test]
async fn too_many_extensions_dont_keep_a_repositorys_skills_from_being_listed() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let has_skills = || home.gateway().index().state.skills.contains_key(ITS);
    assert!(!has_skills());
    let mut too_many = Folder::new().skill("ship");
    for at in 0..=MOST_EXTENSIONS {
        too_many = too_many.panel(&format!("t{at}"), "1");
    }
    home.commits(&too_many);
    home.looks().await.unwrap_err();
    assert!(has_skills());
}

#[tokio::test]
async fn whats_offered_without_its_package_is_read_again() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    home.changes(|step| {
        step.change(|state: &mut State| state.packages.clear());
        Ok(())
    });
    home.looks().await.unwrap();
    home.adds("TOY").await;
}

#[tokio::test]
async fn removing_the_one_with_the_old_name_keeps_whats_from_the_renamed_one() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    home.adds("TOY").await;
    home.changes(|step| {
        step.change(|state: &mut State| {
            let catalog = state.catalogs.get_mut(ITS).unwrap();
            *catalog = Catalog {
                id: 8,
                ..Catalog::clone(catalog)
            }
            .into();
        });
        Ok(())
    });
    let (question, removed) = home.removes_the_repository().await;
    removed.unwrap();
    assert!(!question.text.contains("TOY"), "{}", question.text);
    assert!(home.kept(TOY).is_some());
}

#[tokio::test]
async fn an_older_app_cant_replace_one_from_a_repository_without_asking() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    home.adds("TOY").await;
    let mark = home.mark(TOY);
    let package = toy(&json!({}), "mine");
    let asked = AddExtension {
        from: ExtensionFrom::Tried { package },
        agrees_to: None,
    };
    let refused = add_extension(home.gateway().clone(), home.caller(), asked).await;
    let why = refused.unwrap_err().to_string();
    assert!(why.contains("another one with that name"), "{why}");
    assert_eq!(home.mark(TOY), mark);
}

#[tokio::test]
async fn a_renamed_repository_goes_on_and_another_with_its_old_name_changes_nothing() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    home.adds("TOY").await;
    home.repository.is_renamed("Acme/better");
    home.pushes(Folder::new().panel("toy", "2")).await;
    let source = home.kept(TOY).unwrap().source.unwrap();
    assert_eq!(source.repository, "Acme/better");
    let mark = home.mark(TOY);
    home.repository.is_taken("Acme/better", 8);
    home.repository.there().id = 0;
    home.repository
        .taker_commits(&[Committed::File("README.md", "theirs")]);
    let why = home.looks().await.unwrap_err();
    assert!(why.contains("another repository"), "{why}");
    assert_eq!(home.mark(TOY), mark);
}

#[tokio::test]
async fn one_look_serves_its_skills_and_its_extensions() {
    let home = Home::with(Folder::new().panel("toy", "1").skill("ship")).await;
    home.looks_for_skills().await;
    assert_eq!(home.repository.requests(), (1, 1), "the first look");
    home.looks().await.unwrap();
    home.looks_for_skills().await;
    assert_eq!(home.repository.requests(), (0, 1), "nothing new");
    home.commits(&Folder::new().panel("toy", "2").skill("ship"));
    let fetches = home.repository.fetches();
    home.looks_for_skills().await;
    home.looks().await.unwrap();
    assert_eq!(home.repository.requests(), (1, 1), "a new commit");
    assert_eq!(home.repository.fetches(), fetches + 1);
    home.looks().await.unwrap();
    assert_eq!(home.repository.requests(), (0, 1), "never the same twice");
}

#[tokio::test]
async fn whoever_signs_in_isnt_told_what_was_so_before() {
    let home = Home::with(Folder::new().panel("toy", "1").skill("ship")).await;
    home.tries_skills().await.unwrap();
    home.repository
        .is_only_readable_with(&[("x-access-token", "gho-dana")]);
    home.tries_skills().await.unwrap_err();
    home.gateway().with(|core| {
        let token = Ok(Hidden("gho-dana".to_owned()));
        core.view().github().use_token(token);
        repositories::github_changed(&core.view());
    });
    home.looks().await.unwrap();
}

#[tokio::test]
async fn what_an_older_gateway_read_is_still_known_by_its_id() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    home.adds("TOY").await;
    let mark = home.mark(TOY);
    home.changes(|step| {
        stored_values::set(step.tx(), ValueKind::Repository, &ITS, None::<&()>)?;
        Ok(())
    });
    home.repository.is_renamed("Acme/better");
    home.repository.is_taken("Acme/tools", 8);
    home.repository
        .taker_commits(&[Committed::File("README.md", "theirs")]);
    home.looks().await.unwrap();
    assert_eq!(home.mark(TOY), mark);
    assert_eq!(home.repositories().await[0].name, "Acme/better");

    let known = || repositories::source_of(&home.gateway().core().view(), ITS, ITS).unwrap();
    assert!(known().is_some());
    home.removes_the_repository().await.1.unwrap();
    assert_eq!(known(), None);
}

#[tokio::test]
async fn one_that_cant_be_proven_goes_on_once_its_added_again() {
    let home = Home::new().await;
    home.gives_credentials();
    home.adds_the_repository();
    home.pushes(Folder::new().panel("toy", "1")).await;
    home.adds("TOY").await;
    let mark = home.mark(TOY);
    home.commits(&Folder::new().panel("toy", "2"));
    for _ in 0..2 {
        let why = home.looks().await.unwrap_err();
        assert!(why.contains("add it again"), "{why}");
        assert_eq!(home.mark(TOY), mark);
    }
    let asked = AddRepository {
        repository: ITS.to_owned(),
    };
    for _ in 0..2 {
        let asked = asked.clone();
        add_repository(home.gateway().clone(), home.caller(), asked)
            .await
            .unwrap();
    }
    home.looks().await.unwrap();
    assert_ne!(home.mark(TOY), mark);
    home.commits(&Folder::new().panel("toy", "3"));
    home.looks().await.unwrap_err();
}

#[tokio::test]
async fn one_of_your_own_with_that_name_is_replaced_only_after_a_question() {
    let home = Home::with(Folder::new().panel("toy", "1")).await;
    let mine = toy(&json!({}), "mine");
    let from = ExtensionFrom::Tried {
        package: mine.clone(),
    };
    let asked = AddExtension {
        from,
        agrees_to: None,
    };
    add_extension(home.gateway().clone(), home.caller(), asked)
        .await
        .unwrap();
    let installation = || home.gateway().index().state.installation(TOY);
    let before = installation();
    home.pushes(Folder::new().panel("toy", "2")).await;
    assert_eq!(home.mark(TOY), mine.mark());
    let button = home.button("TOY").await;
    let asks = button.asks.as_ref().unwrap();
    assert_eq!(asks.title, "Replace TOY?");
    let says = "The one you have is from your own files. It goes, with its sign-in, notes and settings. \
                This one starts fresh.";
    assert_eq!(asks.text, says);
    assert_eq!(home.presses(&button).await.unwrap(), None);
    let thread = ThreadId::made_at(1);
    let another = InstalledExtension::without_files(&mine);
    let caller = Asker::Client(home.caller());
    let of = (TOY, &another);
    let prompts = (home.gateway()).with(|core| trial_prompts(&core.view(), &caller, thread, of));
    let text = prompts.keep_button.unwrap().asks.unwrap().text;
    assert!(
        text.starts_with("The one you have is from Acme/tools. It goes"),
        "{text}"
    );
    assert_ne!((home.mark(TOY), installation()), (mine.mark(), before));
    assert_eq!(home.kept(TOY).unwrap().origin(), Origin::Repository(7));
}

#[tokio::test]
async fn removing_a_repository_names_and_removes_whats_from_it() {
    let home = Home::with(Folder::new().panel("toy", "1").skill("ship")).await;
    let old = home.repositories().await.remove(0).remove.unwrap();
    home.adds("TOY").await;
    let ExtensionAction::RemovesRepository(asked) = old.does else {
        panic!("{:?}", old.does)
    };
    let (gateway, mark) = (home.gateway(), home.mark(TOY));
    let refused = remove_repository(gateway.clone(), home.caller(), asked).await;
    assert!(refused.is_err(), "it didn't name TOY");
    assert!(home.kept(TOY).is_some());
    let (question, removed) = home.removes_the_repository().await;
    removed.unwrap();
    assert!(question.text.contains("TOY"), "{}", question.text);
    let state = gateway.index().state;
    assert!(!state.extensions.contains_key(TOY) && state.skills.is_empty());
    assert!(state.extension_repositories.is_empty());
    assert!(home.to_add().await.is_empty());
    let mut core = gateway.core();
    let its = core.view().mine::<State>().clone();
    assert!(its.catalogs.is_empty() && !its.packages.contains_key(&mark));
}

#[tokio::test(flavor = "multi_thread")]
async fn its_clone_goes_with_a_repository_and_not_before() {
    let home = Home::with(Folder::new().panel("toy", "1").skill("ship")).await;
    home.tries_skills().await.unwrap();
    let gateway = home.gateway();
    let clones = gateway.folder().join("clones");
    let is_there = || clones.join("7").exists();
    assert!(is_there());
    let removes = Change::RemoveSkills {
        repository: ITS.to_owned(),
    };
    gateway.set(removes).unwrap();
    tidies_clones(gateway.clone()).await.unwrap();
    assert!(is_there(), "its extensions are still listed");

    let working = tokio::spawn(gateway.clone().works());
    home.removes_the_repository().await.1.unwrap();
    meh_testing::until(async || is_there(), |is_there| !is_there).await;
    working.abort();
    home.adds_the_repository();
    home.looks().await.unwrap();
    assert!(is_there());
    tidies_clones(gateway.clone()).await.unwrap();
    assert!(is_there());
    assert_eq!(names(&home.to_add().await), ["TOY"]);
}

#[tokio::test]
async fn whats_from_a_repository_is_there_after_a_restart_without_github() {
    let home = Home::with(Folder::new().panel("toy", "1").panel("box", "1")).await;
    home.adds("TOY").await;
    let marks = |gateway: &Gateway| gateway.index().extension_catalogs;
    let before = marks(home.gateway());
    assert!(!before.is_empty());
    let fetches = home.repository.fetches();
    home.repository.there().is_gone = true;
    let again = home.bench.opened_again();
    assert!(again.index().state.has_on(TOY));
    assert_eq!(marks(&again), before);
    let list = get_extensions(again.clone(), home.caller(), GetExtensions {}).await;
    let sections = list.unwrap().sections;
    let rows = sections.iter().flat_map(|its| &its.rows);
    let names: Vec<_> = rows.map(|row| &*row.name).collect();
    assert!(
        names.contains(&"TOY") && names.contains(&"BOX"),
        "{names:?}"
    );
    assert_eq!(home.repository.fetches(), fetches);
}

#[tokio::test]
async fn repository_migrations_validate_off_lock_and_count_in_update_diffs() {
    let first = Folder::new()
        .asking("toy", "1", &json!({"database": true, "say": true}))
        .file(
            "extensions/toy/tools.meh/migrations/001_init.sql",
            "CREATE TABLE items (id INTEGER PRIMARY KEY);",
        )
        .asking("broken", "1", &json!({"database": true}))
        .file(
            "extensions/broken/tools.meh/migrations/001_init.sql",
            "ATTACH DATABASE ':memory:' AS nope;",
        );
    let home = Home::with(first).await;
    let rows = home.to_add().await;
    let broken = rows.iter().find(|row| row.name == "BROKEN").unwrap();
    assert!(broken.button.is_none());
    assert!(broken.says.is_some());

    home.adds("TOY").await;
    let updated = Folder::new()
        .asking("toy", "1", &json!({"database": true, "say": true}))
        .file(
            "extensions/toy/tools.meh/migrations/001_init.sql",
            "CREATE TABLE items (id INTEGER PRIMARY KEY);",
        )
        .file(
            "extensions/toy/tools.meh/migrations/002_extra.sql",
            "ALTER TABLE items ADD COLUMN title TEXT;",
        );
    home.pushes(updated).await;
    let page = home.page(TOY).await;
    let review = &page.buttons[0];
    assert_eq!(review.label, "Review");
    let detail = &review
        .asks
        .as_ref()
        .unwrap()
        .source
        .as_ref()
        .unwrap()
        .detail;
    assert!(detail.starts_with("1 file changed"), "{detail}");
}
