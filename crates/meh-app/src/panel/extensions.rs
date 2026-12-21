use crate::shell::Shell;
use gpui_kit::App;
use meh_client::{
    extensions::{threads_below, threads_in},
    link::Link,
};
pub use meh_extensions::Thread as Known;
use meh_extensions::{Ask, Call, Extension, GitHub, Project, Say, ThreadInList, ours};
use meh_link::api::threads::LookInFolder;
use meh_proto::{
    extension::{API, Kept, Needs, Package, is_experimental, is_own, name_of},
    folder::{Found, Look, Place, Watched},
    id::{ProjectId, ThreadId},
    pr::PULL_REQUEST_PANEL,
    remote::github_repository,
    ui::{Glance, Tab as Plugin, View},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Trail {
    watched: Vec<Watched>,
    said: Vec<Say>,
    gone: bool,
}

#[derive(Clone)]
struct Host {
    link: Link,
    thread: ThreadId,
    listed: Vec<ThreadInList>,
    trail: Arc<Mutex<Trail>>,
}

type Answering = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;

impl Host {
    fn new(link: Link, thread: ThreadId, listed: Vec<ThreadInList>) -> Self {
        Self {
            link,
            thread,
            listed,
            trail: Arc::default(),
        }
    }

    fn answer(&self, ask: Ask) -> Answering {
        let host = self.clone();
        Box::pin(async move {
            match ask {
                Ask::Look(look) => {
                    let asked = LookInFolder {
                        thread: host.thread,
                        look: look.clone(),
                    };
                    let seen = host.link.ask(asked).await;
                    let seen = seen.map_err(|error| error.to_string())?;
                    let mut trail = host.trail.lock().unwrap();
                    trail.watched.retain(|it| it.look != look);
                    trail.watched.push(Watched {
                        look,
                        stamp: seen.stamp,
                    });
                    match seen.found {
                        Found::Answer(answer) => Ok(answer),
                        Found::Failed(why) => Err(why),
                        Found::Gone => {
                            trail.gone = true;
                            Err("its folder is gone".to_owned())
                        }
                    }
                }
                Ask::List(_) => Ok(json!(host.listed)),
                Ask::Account(_) => {
                    Err("only settings and a page of an account can ask for that".to_owned())
                }
                Ask::Say(say) => {
                    host.trail.lock().unwrap().said.push(say);
                    Ok(Value::Null)
                }
            }
        })
    }

    fn left(self) -> Trail {
        std::mem::take(&mut self.trail.lock().unwrap())
    }
}

pub struct Drawn {
    pub view: Result<View, String>,
    pub up: Value,
    pub watched: Vec<Watched>,
    pub said: Vec<Say>,
}

pub async fn place_of(link: &Link, thread: ThreadId, written: String) -> Result<Value, String> {
    let look = Look::Find {
        link: written.clone(),
    };
    let seen = link.ask(LookInFolder { thread, look }).await;
    opening(written, seen.ok().map(|seen| seen.found))
}

fn opening(written: String, found: Option<Found>) -> Result<Value, String> {
    let place = match found {
        Some(Found::Failed(why)) => return Err(why),
        Some(Found::Answer(place)) => serde_json::from_value(place).ok(),
        Some(Found::Gone) | None => None,
    };
    Ok(match place {
        Some(Place {
            path,
            line: Some(line),
        }) => json!({"file": path, "line": line}),
        Some(Place { path, line: None }) => json!({"file": path}),
        None => json!({"file": written}),
    })
}

pub async fn draw(
    link: Link,
    it: &Extension,
    thread: Known,
    listed: Vec<ThreadInList>,
    call: Call,
) -> Drawn {
    let host = Host::new(link, thread.id, listed);
    let drawn = it.panel(&thread, &call, |ask| host.answer(ask)).await;
    settle(drawn, host.left())
}

pub async fn draw_page(
    it: &Extension,
    project: &Project,
    listed: &[ThreadInList],
    at: Value,
) -> Result<meh_extensions::Drawn, String> {
    let answer = |ask| async move {
        match ask {
            Ask::List(_) => Ok(json!(listed)),
            Ask::Look(_) | Ask::Say(_) | Ask::Account(_) => {
                Err("a page can't ask for that".to_owned())
            }
        }
    };
    it.page(project, at, answer).await
}

impl Drawn {
    pub fn page(drawn: Result<meh_extensions::Drawn, String>) -> Self {
        settle(drawn, Trail::default())
    }
}

fn settle(drawn: Result<meh_extensions::Drawn, String>, trail: Trail) -> Drawn {
    let Trail {
        watched,
        said,
        gone,
    } = trail;
    let (view, up) = match drawn {
        _ if gone => (Ok(no_folder()), Value::Null),
        Ok(drawn) => (Ok(drawn.view), drawn.up),
        Err(why) => (Err(why), Value::Null),
    };
    Drawn {
        view,
        up,
        watched,
        said,
    }
}

fn no_folder() -> View {
    View::nothing(
        "No folder",
        "It's been cleaned up. Send a message to bring it back.",
    )
}

pub async fn glances(
    link: Link,
    all: Vec<Arc<Extension>>,
    thread: Known,
) -> (Vec<Plugin>, Vec<Watched>) {
    let mut plugins = vec![];
    let mut watched = vec![];
    let has_tab = |it: &Arc<Extension>| it.is.panel.is_some() || it.is_tried;
    for it in all.into_iter().filter(has_tab) {
        let host = Host::new(link.clone(), thread.id, vec![]);
        let glance = it.glance(&thread, |ask| host.answer(ask)).await;
        let glance = glance.unwrap_or_else(|why| {
            tracing::warn!(meh.panel = it.id, "couldn't glance: {why}");
            None
        });
        plugins.push(Plugin {
            id: it.id.clone(),
            name: it.is.tab().name.clone(),
            icon: it.is.tab().icon.clone(),
            badge: glance.as_ref().and_then(|glance| glance.badge),
            glance: glance.map(|it| Glance {
                says: it.says,
                more: it.more,
                counts: it.counts,
                failed: it.failed,
            }),
            ..Plugin::default()
        });
        for it in host.left().watched {
            watched.retain(|had: &Watched| had.look != it.look);
            watched.push(it);
        }
    }
    (plugins, watched)
}

pub struct Rehearsed {
    pub drew: Result<String, String>,
    pub watched: Vec<Watched>,
}

#[derive(Clone)]
pub struct Lists {
    pub below: Vec<ThreadInList>,
    pub project: Project,
    pub threads: Vec<ThreadInList>,
}

pub async fn rehearse(link: Link, it: &Extension, thread: Known, lists: Lists) -> Rehearsed {
    let host = Host::new(link.clone(), thread.id, vec![]);
    let glance = it.glance(&thread, |ask| host.answer(ask)).await;
    let call = Call::Panel { at: Value::Null };
    let drawn = draw(link, it, thread, lists.below, call).await;
    let page = match it.is.page_of_a_project() {
        Some(_) => {
            let page = draw_page(it, &lists.project, &lists.threads, Value::Null).await;
            Some(page.map(|page| page.view).map_err(|why| match it.is.panel {
                Some(_) => format!("page: {why}"),
                None => why,
            }))
        }
        None => None,
    };
    let drew = glance
        .map_err(|why| format!("glance: {why}"))
        .and_then(|glance| {
            let panel = drawn.view?;
            let page = page.transpose()?;
            Ok(match (&it.is.panel, page) {
                (Some(_), Some(page)) => json!({"overview": glance, "panel": panel, "page": page}),
                (None, Some(page)) => json!({ "page": page }),
                (_, None) => json!({"overview": glance, "panel": panel}),
            }
            .to_string())
        });
    let mut watched = host.left().watched;
    let more = drawn.watched.into_iter();
    watched.extend(
        more.filter(|it| watched.iter().all(|had| had.look != it.look))
            .collect::<Vec<_>>(),
    );
    Rehearsed { drew, watched }
}

pub fn is_an_extension(id: &str) -> bool {
    is_own(id) || ours().iter().any(|it| it.id == id)
}

pub fn in_words(all: &[String]) -> String {
    match all {
        [some @ .., last] if !some.is_empty() => format!("{} and {last}", some.join(", ")),
        _ => all.concat(),
    }
}

fn trust(so_only: &str) -> String {
    format!("Its program can do anything you can, so only {so_only} if you trust who made it.")
}

fn its_command(it: &Extension) -> Vec<(String, String)> {
    let program = it.program.iter();
    let commands = program.map(|it| ("The program".to_owned(), it.words()));
    commands.collect()
}

pub fn to_let_run(it: &Extension) -> (String, Vec<(String, String)>) {
    let text = format!("Only in this thread. {}", trust("let it"));
    (text, its_command(it))
}

pub fn to_agree_to(it: &Extension) -> (String, Vec<(String, String)>) {
    let is_only_of_its_account = it.is.panel.is_none() && it.is.page_of_its_account().is_some();
    let everywhere = match it.is_only_a_page() {
        true => "You'll have it for every project. Search for it to open it.",
        false if is_only_of_its_account => "Search for it to open it.",
        false => "You'll have it in every thread.",
    };
    let text = match it.program {
        Some(_) => format!("{everywhere} {}", trust("keep it")),
        None => everywhere.to_owned(),
    };
    (text, its_command(it))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stands {
    Works,
    NeedsANewerMeh,
    NeedsANewerGateway,
    Broken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub about: String,
    pub needs: Option<Needs>,
    pub brings_tools: bool,
    pub is_experimental: bool,
    pub stands: Stands,
}

impl Listed {
    fn ours(it: &Extension) -> Self {
        Self {
            id: it.id.clone(),
            name: it.is.shown_as().name.clone(),
            icon: it.is.shown_as().icon.clone(),
            about: it.about.clone(),
            needs: it.is.needs,
            brings_tools: it.brings.tools.is_some(),
            is_experimental: it.is_experimental,
            stands: Stands::Works,
        }
    }

    fn kept(id: &str, kept: &Kept, package: Option<&Package>, is_broken: bool) -> Self {
        let manifest: Value = serde_json::from_str(&kept.manifest).unwrap_or_default();
        let its = &manifest["extensions"]["tools.meh"];
        let says = |what: &str| {
            let parts = ["panel", "page", "screens"].iter().map(|it| &its[*it]);
            let mut all = [its].into_iter().chain(parts).map(|it| &it[what]);
            all.find_map(|it| it.as_str().filter(|it| !it.trim().is_empty()))
        };
        let is_newer = its["api"].as_u64() > Some(API.into());
        Self {
            id: id.to_owned(),
            name: says("name").unwrap_or(name_of(id)).to_owned(),
            icon: says("icon").unwrap_or("puzzle").to_owned(),
            about: manifest["description"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            needs: its["needs"].as_str().and_then(Needs::named),
            brings_tools: package.is_some_and(|its| its.brings().tools.is_some()),
            is_experimental: is_experimental(&kept.manifest),
            stands: match is_broken {
                _ if kept.mark.is_empty() => Stands::NeedsANewerGateway,
                _ if is_newer => Stands::NeedsANewerMeh,
                true => Stands::Broken,
                false => Stands::Works,
            },
        }
    }
}

type Tried = (String, Option<Arc<Extension>>);

#[derive(Default)]
pub struct Loaded(RefCell<BTreeMap<String, Tried>>);

impl Loaded {
    fn all(
        &self,
        kept: &BTreeMap<String, Kept>,
        here: &BTreeMap<String, Package>,
    ) -> Vec<Arc<Extension>> {
        self.follow(kept, here);
        let loaded = self.0.borrow();
        loaded.values().filter_map(|(_, it)| it.clone()).collect()
    }

    fn listed(
        &self,
        kept: &BTreeMap<String, Kept>,
        here: &BTreeMap<String, Package>,
    ) -> Vec<Listed> {
        self.follow(kept, here);
        let loaded = self.0.borrow();
        let is_broken = |id: &str| loaded.get(id).is_some_and(|(_, it)| it.is_none());
        let all = kept.iter();
        all.map(|(id, kept)| Listed::kept(id, kept, here.get(&kept.mark), is_broken(id)))
            .collect()
    }

    fn follow(&self, kept: &BTreeMap<String, Kept>, here: &BTreeMap<String, Package>) {
        let mut loaded = self.0.borrow_mut();
        loaded.retain(|id, _| kept.contains_key(id));
        for (id, kept) in kept {
            let Some(package) = here.get(&kept.mark) else {
                continue;
            };
            if loaded.get(id).is_some_and(|(mark, _)| *mark == kept.mark) {
                continue;
            }
            let it = Extension::kept(id, package);
            let it = it.inspect_err(|why| {
                tracing::warn!(meh.panel = name_of(id), "couldn't load it: {why}");
            });
            let it = it.ok().map(Arc::new);
            loaded.insert(id.clone(), (kept.mark.clone(), it));
        }
    }
}

pub fn in_order(plugins: impl IntoIterator<Item = Plugin>) -> Vec<Plugin> {
    const ORDER: [&str; 5] = [
        "changes",
        PULL_REQUEST_PANEL,
        "terminal",
        "preview",
        "files",
    ];
    let mut all: Vec<_> = plugins.into_iter().collect();
    all.sort_by_key(|plugin| {
        let at = ORDER.iter().position(|id| *id == plugin.id);
        at.unwrap_or(ORDER.len())
    });
    all
}

impl Shell {
    pub fn all_extensions(&self, cx: &App) -> Vec<Arc<Extension>> {
        let hub = self.hub.read(cx);
        let kept = &hub.index.state.extensions;
        ours()
            .iter()
            .cloned()
            .chain(self.loaded.all(kept, hub.packages.here()))
            .collect()
    }

    pub fn listed_extensions(&self, cx: &App) -> Vec<Listed> {
        let hub = self.hub.read(cx);
        let kept = &hub.index.state.extensions;
        let kept = self.loaded.listed(kept, hub.packages.here());
        let ours = ours().iter().map(|it| Listed::ours(it));
        let mut all: Vec<_> = ours.chain(kept).collect();
        all.sort_by_key(|it| it.stands != Stands::Works);
        all
    }

    pub fn is_extension_coming(&self, id: &str, cx: &App) -> bool {
        let hub = self.hub.read(cx);
        let state = &hub.index.state;
        let kept = state.extensions.get(id);
        kept.is_some_and(|kept| !hub.packages.here().contains_key(&kept.mark))
            && !state.extensions_off.contains(id)
    }

    pub fn extension(&self, id: &str, cx: &App) -> Option<Arc<Extension>> {
        self.all_extensions(cx).into_iter().find(|it| it.id == id)
    }

    pub fn those_on(&self, cx: &App) -> Vec<Arc<Extension>> {
        let off = &self.hub.read(cx).index.state.extensions_off;
        let mut all = self.all_extensions(cx);
        all.retain(|it| !off.contains(&it.id));
        all
    }

    pub fn extensions(&self, cx: &App) -> Vec<Arc<Extension>> {
        let tried = self.side.trial.it.clone();
        let mut all = self.those_on(cx);
        all.retain(|it| tried.as_ref().is_none_or(|tried| tried.id != it.id));
        all.into_iter().chain(tried).collect()
    }

    fn in_list(&self, threads: Vec<ThreadId>, cx: &App) -> Vec<ThreadInList> {
        let index = &self.hub.read(cx).index;
        let known = threads.into_iter().filter_map(|id| {
            let listed = index.threads.get(&id)?;
            Some(ThreadInList {
                id,
                title: listed.summary.title.clone(),
                parent: listed.summary.parent,
                state: listed.status.is,
            })
        });
        known.collect()
    }

    pub fn threads_for(&self, it: &Extension, project: ProjectId, cx: &App) -> Vec<ThreadInList> {
        match it.is.scopes.threads {
            true => self.in_list(threads_in(&self.hub.read(cx).index, project), cx),
            false => vec![],
        }
    }

    pub fn subthreads_for(&self, it: &Extension, thread: ThreadId, cx: &App) -> Vec<ThreadInList> {
        match it.is.scopes.threads {
            true => self.in_list(threads_below(&self.hub.read(cx).index, thread), cx),
            false => vec![],
        }
    }

    pub fn lists(&self, thread: ThreadId, cx: &App) -> Option<Lists> {
        let index = &self.hub.read(cx).index;
        let project = index.threads.get(&thread)?.project;
        Some(Lists {
            below: self.in_list(threads_below(index, thread), cx),
            project: self.known_project(project, cx)?,
            threads: self.in_list(threads_in(index, project), cx),
        })
    }

    pub fn known_project(&self, id: ProjectId, cx: &App) -> Option<Project> {
        let its = self.hub.read(cx).index.state.projects.get(&id)?;
        Some(Project {
            id,
            name: its.name.clone(),
        })
    }

    pub fn known(&self, thread: ThreadId, cx: &App) -> Option<Known> {
        let index = &self.hub.read(cx).index;
        let listed = index.threads.get(&thread)?;
        let project = index.state.projects.get(&listed.project);
        let remote = project.and_then(|project| project.remote.as_deref());
        let repository = remote.and_then(github_repository);
        Some(Known {
            id: thread,
            title: listed.summary.title.clone(),
            project: project.map(|it| it.name.clone()).unwrap_or_default(),
            is_chat: project.is_some_and(|it| it.is_for_chats),
            pull_request: listed.summary.pr.clone(),
            github: repository.map(|repository| GitHub { repository }),
            notes: listed.summary.notes.clone(),
            choices: project.map(|it| it.choices.clone()).unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toy(name: &str, api: u32) -> Package {
        let manifest = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {
            "api": api, "panel": {"name": name, "icon": "box"},
        }}});
        let code = "export default { panel: () => null };";
        Package::new(manifest.to_string(), code)
    }

    #[derive(Default)]
    struct Office {
        loaded: Loaded,
        kept: BTreeMap<String, Kept>,
        here: BTreeMap<String, Package>,
    }

    impl Office {
        fn keeps(&mut self, id: &str, package: &Package) {
            let kept = Kept::without_files(package);
            self.kept.insert(id.to_owned(), kept);
        }

        fn gets(&mut self, package: Package) {
            self.here.insert(package.mark(), package);
        }

        fn all(&self) -> Vec<Arc<Extension>> {
            self.loaded.all(&self.kept, &self.here)
        }

        fn listed(&self) -> Vec<(String, Stands)> {
            let listed = self.loaded.listed(&self.kept, &self.here).into_iter();
            listed.map(|it| (it.name, it.stands)).collect()
        }
    }

    #[test]
    fn a_program_is_shown_and_you_are_asked_to_trust_it() {
        let mut package = toy("Toy", 1);
        let (text, commands) = to_agree_to(&Extension::own(&package).unwrap());
        assert!(!text.contains("trust") && commands.is_empty(), "{text}");
        let servers = json!({"mcpServers": {"toy": {"command": "node", "args": ["a.mjs"]}}});
        let servers = servers.to_string().into();
        package.files.insert("mcp.json".to_owned(), servers);
        let it = Extension::own(&package).unwrap();
        let (text, commands) = to_agree_to(&it);
        assert!(text.contains("only keep it if you trust"), "{text}");
        let [(_, command)] = &commands[..] else {
            panic!("{commands:?}")
        };
        assert_eq!(command, "node a.mjs");
        let (text, same_commands) = to_let_run(&it);
        assert!(text.contains("only let it if you trust"), "{text}");
        assert_eq!(same_commands, commands);
    }

    #[test]
    fn one_with_only_a_page_says_where_it_will_be_and_is_listed_by_its_name() {
        let manifest = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {
            "api": 1, "page": {"name": "States", "icon": "columns-3"},
        }}});
        let code = "export default { page: () => null };";
        let package = Package::new(manifest.to_string(), code);
        let (text, _) = to_agree_to(&Extension::own(&package).unwrap());
        assert!(text.contains("for every project"), "{text}");
        let of_account = manifest
            .to_string()
            .replace(r#""api":1"#, r#""api":3,"account":{"authorize":"https://acme.dev/a","token":"https://acme.dev/t","client":"1","hosts":{"acme.dev":"Bearer"}}"#)
            .replace(r#""icon":"columns-3""#, r#""icon":"columns-3","of":"account""#);
        let of_account = Package::new(of_account, code);
        let (text, _) = to_agree_to(&Extension::own(&of_account).unwrap());
        assert_eq!(text, "Search for it to open it.");
        let mut its = Office::default();
        its.keeps("own:toy", &package);
        assert_eq!(its.listed(), [("States".to_owned(), Stands::Works)]);
    }

    #[test]
    fn a_kept_one_is_loaded_once_and_again_when_it_is_replaced() {
        let (one, two) = (toy("One", 1), toy("Two", 1));
        let mut its = Office::default();
        its.keeps("own:toy", &one);
        assert!(its.all().is_empty(), "its files aren't here yet");
        assert_eq!(its.listed(), [("One".to_owned(), Stands::Works)]);
        its.gets(one);
        let first = its.all().remove(0);
        assert_eq!(first.id, "own:toy");
        assert!(Arc::ptr_eq(&first, &its.all()[0]));

        its.keeps("own:toy", &two);
        assert!(Arc::ptr_eq(&first, &its.all()[0]), "until the next is here");
        its.gets(two);
        assert_eq!(its.all()[0].is.shown_as().name, "Two");
        its.kept.clear();
        assert!(its.all().is_empty());
    }

    #[test]
    fn one_that_doesnt_work_is_still_known_by_its_name_and_says_what_it_needs() {
        let asks_sentry = json!({"name": "errors", "description": "", "extensions": {"tools.meh": {
            "api": 1, "panel": {"name": "Sentry", "icon": "bug"}, "scopes": {"ask": ["mcp.sentry.dev"]},
        }}});
        let errors = Package::new(asks_sentry.to_string(), "export default {};");
        let bad = Package::new("{", "");
        let newer = toy("Newer", API + 1);
        let mut its = Office::default();
        for (id, package) in [
            ("own:bad", bad),
            ("own:errors", errors),
            ("own:newer", newer),
        ] {
            its.keeps(id, &package);
            its.gets(package);
        }
        let from_an_older_gateway = serde_json::to_value(toy("Old", 1)).unwrap();
        let kept = serde_json::from_value(from_an_older_gateway).unwrap();
        its.kept.insert("own:old".to_owned(), kept);
        assert!(its.all().is_empty());
        let is = |name: &str, stands| (name.to_owned(), stands);
        assert_eq!(
            its.listed(),
            [
                is("bad", Stands::Broken),
                is("Sentry", Stands::Broken),
                is("Newer", Stands::NeedsANewerMeh),
                is("Old", Stands::NeedsANewerGateway),
            ]
        );
    }

    #[test]
    fn a_link_opens_where_the_worker_found_it_or_as_written_if_it_cant_look() {
        let opens = |found| opening("./a.rs:4".to_owned(), found);
        let answer = |place| opens(Some(Found::Answer(place)));
        let found = json!({"file": "a.rs", "line": 4});
        assert_eq!(answer(json!({"path": "a.rs", "line": 4})), Ok(found));
        assert_eq!(answer(json!({"path": "a.rs"})), Ok(json!({"file": "a.rs"})));
        let written = Ok(json!({"file": "./a.rs:4"}));
        assert_eq!(opens(None), written);
        assert_eq!(opens(Some(Found::Gone)), written);
        let outside = "that's outside this thread's folder".to_owned();
        assert_eq!(opens(Some(Found::Failed(outside.clone()))), Err(outside));
    }

    #[test]
    fn ours_stand_where_they_always_did() {
        let plugin = |id: &str| Plugin {
            id: id.into(),
            ..Plugin::default()
        };
        let all = ["info", "files", "terminal", "changes"].map(plugin);
        let all: Vec<_> = in_order(all).into_iter().map(|it| it.id).collect();
        assert_eq!(all, ["changes", "terminal", "files", "info"]);
    }
    #[test]
    fn without_its_folder_a_thread_says_so_whatever_the_extension_made_of_it() {
        let trail = || Trail {
            gone: true,
            ..Trail::default()
        };
        let drawn = meh_extensions::Drawn {
            view: View::Text { text: "0".into() },
            up: Value::Null,
        };
        for made in [Err("its folder is gone".to_owned()), Ok(drawn)] {
            let shown = settle(made, trail()).view;
            assert!(matches!(shown, Ok(View::Nothing { title, .. }) if title == "No folder"));
        }
    }
}
