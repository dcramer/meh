use super::{
    super::repositories::{Catalog, look, reading::MOST_EXTENSIONS},
    *,
};
use crate::gateway::{
    bench::remote_repository::RemoteRepository,
    components::extensions::requests::{
        add_from_repository, get_extension, get_extensions, remove_repository,
    },
};
use meh_link::api::extensions::{
    AddRepository, ExtensionOn, GetExtension, GetExtensions,
    shown::{Another, Button, Does, Extensions, Page, Question, Repository, Row},
};
use meh_proto::{
    extension::{Origin, SERVERS},
    id::DeviceId,
};
use meh_testing::Committed;

const ITS: &str = "acme/tools";

struct Home {
    bench: Bench,
    repository: RemoteRepository,
}

fn manifest(name: &str, scopes: &Value) -> String {
    let ours = json!({"api": API, "name": name.to_uppercase(), "scopes": scopes,
        "panel": {"name": name.to_uppercase(), "icon": "box"}});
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

    fn changes(&self, change: impl FnOnce(&mut crate::gateway::Step) -> Result<()>) {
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

    async fn looks(&self) -> std::result::Result<(), String> {
        let looked = look(self.gateway().clone(), ITS.to_owned()).await;
        self.updates();
        looked.map(drop).map_err(|failed| failed.why.words)
    }

    fn updates(&self) {
        let mut core = self.gateway().core();
        core.save(While::ItsTheGateway, Keep::ForSure, |step| {
            let due = updating::due(step.mine(), step.settings(), Version::own());
            due.iter()
                .try_for_each(|offer| keeping::keep_offered(step, offer))
        })
        .unwrap();
    }

    fn caller(&self) -> Caller {
        let gateway = self.gateway();
        gateway.lets_in(gateway.id(), &[Scope::Admin]).unwrap()
    }

    async fn list(&self) -> Extensions {
        let gateway = self.gateway().clone();
        get_extensions(gateway, self.caller(), GetExtensions {})
            .await
            .unwrap()
    }

    async fn page(&self, extension: &str) -> Page {
        let extension = extension.parse().unwrap();
        let gateway = self.gateway().clone();
        get_extension(gateway, self.caller(), GetExtension { extension })
            .await
            .unwrap()
    }

    async fn to_add(&self) -> Vec<Row> {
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
        let Does::AddsFromRepository(asked) = button.does.clone() else {
            panic!("{button:?}")
        };
        add_from_repository(self.gateway().clone(), self.caller(), asked).await
    }

    async fn adds(&self, name: &str) {
        let button = self.button(name).await;
        assert_eq!(self.presses(&button).await.unwrap(), None);
    }

    fn kept(&self, extension: &str) -> Option<Kept> {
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
        let Does::RemovesRepository(asked) = button.does else {
            panic!("{:?}", button.does)
        };
        let removed = remove_repository(self.gateway().clone(), self.caller(), asked).await;
        (button.asks.unwrap(), removed)
    }
}

fn names(rows: &[Row]) -> Vec<&str> {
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
    home.commits(&Folder::new().panel("toy", "theirs"));
    let why = home.looks().await.unwrap_err();
    assert!(why.contains("another repository"), "{why}");
    assert_eq!(home.mark(TOY), mark);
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
    assert_eq!(button.asks.as_ref().unwrap().title, "Replace TOY?");
    assert_eq!(home.presses(&button).await.unwrap(), None);
    assert_ne!((home.mark(TOY), installation()), (mine.mark(), before));
    assert_eq!(home.kept(TOY).unwrap().origin(), Origin::Repository(7));
}

#[tokio::test]
async fn removing_a_repository_names_and_removes_whats_from_it() {
    let home = Home::with(Folder::new().panel("toy", "1").skill("ship")).await;
    let old = home.repositories().await.remove(0).remove.unwrap();
    home.adds("TOY").await;
    let Does::RemovesRepository(asked) = old.does else {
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
