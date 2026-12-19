use crate::{shell::Shell, ui::sentence};
use gpui_kit::App;
use meh_client::link::Link;
pub use meh_extensions::Thread as Known;
use meh_extensions::{Ask, Call, Extension, GitHub, Outside, Say, ours};
use meh_link::api::AskOutside;
use meh_proto::{
    extension::{By, May, Package, is_own, name_of, service_name},
    folder::{Found, Look, Place, Watched},
    id::ThreadId,
    pr::github_repository,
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

const UNSAID: &str = "something with what others wrote elsewhere, which isn't repeated here. Ask \
                      them how it looks.";

const ASKED_WITHIN_S: u64 = 60;

#[derive(Default)]
struct Trail {
    watched: Vec<Watched>,
    said: Vec<Say>,
    gone: bool,
    asked: bool,
    trouble: Option<String>,
}

#[derive(Clone)]
struct Host {
    link: Link,
    thread: ThreadId,
    by: By,
    trail: Arc<Mutex<Trail>>,
}

type Answering = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;

impl Host {
    fn new(link: Link, thread: ThreadId, it: &Extension) -> Self {
        Self {
            link,
            thread,
            by: By {
                id: it.id.clone(),
                mark: it.mark.clone(),
                tried: it.trial.is_some(),
            },
            trail: Arc::default(),
        }
    }

    fn answer(&self, ask: Ask) -> Answering {
        let host = self.clone();
        Box::pin(async move {
            match ask {
                Ask::Look(look) => {
                    let seen = host.link.look(host.thread, look.clone()).await;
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
                Ask::Outside(outside) => {
                    let by = host.by.clone();
                    host.trail.lock().unwrap().asked = true;
                    let Outside::Ask { url } = outside;
                    let ask = AskOutside {
                        url,
                        at_most_s: ASKED_WITHIN_S,
                        by: Some(by),
                    };
                    let known = host.link.ask_outside(host.thread, ask).await;
                    let known = known.map_err(|error| error.to_string())?;
                    if known.trouble.is_some() {
                        host.trail.lock().unwrap().trouble = known.trouble;
                    }
                    Ok(known.is)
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
    pub asked: bool,
}

pub async fn place_of(link: &Link, thread: ThreadId, written: String) -> Result<Value, String> {
    let look = Look::Find {
        link: written.clone(),
    };
    let seen = link.look(thread, look).await;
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

pub async fn draw(link: Link, it: &Extension, thread: Known, call: Call) -> Drawn {
    let host = Host::new(link, thread.id, it);
    let drawn = it.panel(&thread, &call, |ask| host.answer(ask)).await;
    settle(drawn, host.left())
}

fn settle(drawn: Result<meh_extensions::Drawn, String>, trail: Trail) -> Drawn {
    let Trail {
        watched,
        said,
        gone,
        asked,
        trouble,
    } = trail;
    let (view, up) = match drawn {
        _ if gone => (Ok(no_folder()), Value::Null),
        Ok(drawn) => (Ok(with_trouble(drawn.view, trouble)), drawn.up),
        Err(why) => (Err(why), Value::Null),
    };
    Drawn {
        view,
        up,
        watched,
        said,
        asked,
    }
}

fn with_trouble(view: View, trouble: Option<String>) -> View {
    match trouble {
        None => view,
        Some(trouble) => View::Column {
            children: vec![
                View::Quiet {
                    text: sentence(&trouble),
                },
                view,
            ],
        },
    }
}

fn no_folder() -> View {
    View::Nothing {
        title: "No folder".into(),
        text: "It's been cleaned up. Send a message to bring it back.".into(),
    }
}

pub async fn glances(
    link: Link,
    all: Vec<Arc<Extension>>,
    thread: Known,
) -> (Vec<Plugin>, Vec<Watched>) {
    let mut plugins = vec![];
    let mut watched = vec![];
    let has_tab = |it: &Arc<Extension>| it.is.panel.is_some() || it.trial.is_some();
    for it in all.into_iter().filter(has_tab) {
        let host = Host::new(link.clone(), thread.id, &it);
        let glance = it.glance(&thread, |ask| host.answer(ask)).await;
        let glance = glance.unwrap_or_else(|why| {
            tracing::warn!(meh.panel = it.id, "couldn't glance: {why}");
            None
        });
        plugins.push(Plugin {
            id: it.id.clone(),
            name: it.is.shown_as().name.clone(),
            icon: it.is.shown_as().icon.clone(),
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

pub async fn rehearse(link: Link, it: &Extension, thread: Known) -> Rehearsed {
    let host = Host::new(link.clone(), thread.id, it);
    let glance = it.glance(&thread, |ask| host.answer(ask)).await;
    let call = Call::Panel { at: Value::Null };
    let drawn = draw(link, it, thread, call).await;
    let has_asked = drawn.asked || host.trail.lock().unwrap().asked;
    let drew = glance
        .map_err(|why| format!("glance: {why}"))
        .and_then(|glance| Ok(json!({"overview": glance, "panel": drawn.view?}).to_string()));
    let drew = drew.map(|drew| if has_asked { UNSAID.to_owned() } else { drew });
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

pub fn services(may: &May) -> String {
    let names = may.ask.iter().map(|to| service_name(to).to_owned());
    in_words(&names.collect::<Vec<_>>())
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
    let everywhere = "You'll have it in every thread.";
    let text = match it.program {
        Some(_) => format!("{everywhere} {}", trust("keep it")),
        None => everywhere.to_owned(),
    };
    (text, its_command(it))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unloadable {
    pub id: String,
    pub name: String,
}

impl Unloadable {
    fn new(id: &str, package: &Package) -> Self {
        let manifest: Value = serde_json::from_str(&package.manifest).unwrap_or_default();
        let its = &manifest["extensions"]["tools.meh"];
        let mut names = ["panel", "screens"].iter().map(|it| &its[*it]["name"]);
        let name = names.find_map(|name| name.as_str().filter(|name| !name.trim().is_empty()));
        Self {
            id: id.to_owned(),
            name: name.unwrap_or(name_of(id)).to_owned(),
        }
    }
}

type Kept = (Package, Result<Arc<Extension>, Unloadable>);

#[derive(Default)]
pub struct Loaded(RefCell<BTreeMap<String, Kept>>);

impl Loaded {
    fn all(&self, kept: &BTreeMap<String, Package>) -> Vec<Arc<Extension>> {
        self.follow(kept);
        let loaded = self.0.borrow();
        let all = loaded.values().filter_map(|(_, it)| it.as_ref().ok());
        all.cloned().collect()
    }

    fn unloadable(&self, kept: &BTreeMap<String, Package>) -> Vec<Unloadable> {
        self.follow(kept);
        let loaded = self.0.borrow();
        let all = loaded.values().filter_map(|(_, it)| it.as_ref().err());
        all.cloned().collect()
    }

    fn follow(&self, kept: &BTreeMap<String, Package>) {
        let mut loaded = self.0.borrow_mut();
        loaded.retain(|id, (package, _)| kept.get(id) == Some(package));
        for (id, package) in kept {
            loaded.entry(id.clone()).or_insert_with(|| {
                let it = Extension::own(package);
                let it = it.inspect_err(|why| {
                    tracing::warn!(meh.panel = name_of(id), "couldn't load it: {why}");
                });
                let it = it.map(Arc::new).map_err(|_| Unloadable::new(id, package));
                (package.clone(), it)
            });
        }
    }
}

pub fn in_order(plugins: impl IntoIterator<Item = Plugin>) -> Vec<Plugin> {
    const ORDER: [&str; 6] = [
        "changes",
        "pull_request",
        "terminal",
        "preview",
        "files",
        "usage",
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
        let kept = &self.hub.read(cx).index.state.extensions;
        ours()
            .iter()
            .cloned()
            .chain(self.loaded.all(kept))
            .collect()
    }

    pub fn unloadable_extensions(&self, cx: &App) -> Vec<Unloadable> {
        self.loaded
            .unloadable(&self.hub.read(cx).index.state.extensions)
    }

    pub fn extension(&self, id: &str, cx: &App) -> Option<Arc<Extension>> {
        self.all_extensions(cx).into_iter().find(|it| it.id == id)
    }

    pub fn extensions(&self, cx: &App) -> Vec<Arc<Extension>> {
        let off = &self.hub.read(cx).index.state.extensions_off;
        let tried = self.side.trial.it.clone();
        let mut all = self.all_extensions(cx);
        all.retain(|it| {
            !off.contains(&it.id) && tried.as_ref().is_none_or(|tried| tried.id != it.id)
        });
        all.into_iter().chain(tried).collect()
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
            github: repository.map(|repository| GitHub {
                repository,
                me: index
                    .github
                    .who
                    .clone()
                    .filter(|_| index.github.is_signed_in()),
            }),
            notes: listed.summary.notes.clone(),
            choices: project.map(|it| it.choices.clone()).unwrap_or_default(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_shown_and_you_are_asked_to_trust_it() {
        let offers = meh_extensions::offered().iter().map(|it| &it.it);
        let (browser, rest): (Vec<_>, Vec<_>) = offers.partition(|it| it.program.is_some());
        let (text, commands) = to_agree_to(browser[0]);
        assert!(text.contains("only keep it if you trust"), "{text}");
        let [(_, command)] = &commands[..] else {
            panic!("{commands:?}")
        };
        assert_eq!(command, "node server.mjs npx -y @playwright/mcp@0.0.88");
        let (text, same_commands) = to_let_run(browser[0]);
        assert!(text.contains("only let it if you trust"), "{text}");
        assert_eq!(same_commands, commands);
        let (text, commands) = to_agree_to(rest[0]);
        assert!(!text.contains("trust") && commands.is_empty(), "{text}");
    }

    #[test]
    fn a_kept_one_is_loaded_once_and_again_when_it_is_replaced() {
        let package = |name: &str| {
            let manifest = json!({"name": "toy", "description": "A toy", "extensions": {"tools.meh": {
                "api": 1, "panel": {"name": name, "icon": "box"},
            }}});
            Package::new(
                manifest.to_string(),
                "export default { panel: () => null };",
            )
        };
        let loaded = Loaded::default();
        let mut kept = BTreeMap::from([("own:toy".to_owned(), package("One"))]);
        let first = loaded.all(&kept);
        assert_eq!(first[0].id, "own:toy");
        assert!(Arc::ptr_eq(&first[0], &loaded.all(&kept)[0]));
        kept.insert("own:toy".into(), package("Two"));
        assert_eq!(loaded.all(&kept)[0].is.shown_as().name, "Two");
        kept.insert(
            "own:bad".into(),
            Package {
                manifest: "{".into(),
                ..package("")
            },
        );
        assert_eq!(loaded.all(&kept).len(), 1);
        assert!(loaded.all(&BTreeMap::new()).is_empty());
    }

    #[test]
    fn one_that_no_longer_works_is_still_known_by_its_name() {
        let asks_sentry = json!({"name": "errors", "description": "", "extensions": {"tools.meh": {
            "api": 1, "panel": {"name": "Sentry", "icon": "bug"}, "may": {"ask": ["mcp.sentry.dev"]},
        }}});
        let package = |manifest: String| Package::new(manifest, "export default {};");
        let kept = BTreeMap::from([
            ("own:bad".to_owned(), package("{".to_owned())),
            ("own:errors".to_owned(), package(asks_sentry.to_string())),
        ]);
        let loaded = Loaded::default();
        assert!(loaded.all(&kept).is_empty());
        let known = loaded.unloadable(&kept).into_iter();
        let known: Vec<_> = known.map(|it| (it.id, it.name)).collect();
        let is = |id: &str, name: &str| (id.to_owned(), name.to_owned());
        assert_eq!(known, [is("own:bad", "bad"), is("own:errors", "Sentry")]);
        assert!(loaded.unloadable(&BTreeMap::new()).is_empty());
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
        let all = ["info", "usage", "files", "terminal", "changes"].map(plugin);
        let all: Vec<_> = in_order(all).into_iter().map(|it| it.id).collect();
        assert_eq!(all, ["changes", "terminal", "files", "usage", "info"]);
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
