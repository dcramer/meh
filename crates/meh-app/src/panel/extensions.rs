use crate::{shell::Shell, ui::sentence};
use gpui_kit::App;
use meh_client::link::Link;
pub use meh_extensions::Thread as Known;
use meh_extensions::{Ask, Call, Extension, GitHub, Outside, Say, ours};
use meh_link::{
    api::{AskOutside, CallService},
    popular::service_name,
};
use meh_proto::{
    extension::{By, May, Package, Program, Reads, is_own, name_of},
    folder::{Found, Look, Watched},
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
const CALLED_WITHIN_S: u64 = 300;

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
                    let look = match look {
                        Look::Screen { .. } => Look::Screen {
                            by: host.by.id.clone(),
                        },
                        look => look,
                    };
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
                    let known = match outside {
                        Outside::Ask { url } => {
                            let ask = AskOutside {
                                url,
                                at_most_s: ASKED_WITHIN_S,
                                by: Some(by),
                            };
                            host.link.ask_outside(host.thread, ask).await
                        }
                        Outside::Call {
                            service,
                            tool,
                            input,
                        } => {
                            let call = CallService {
                                service,
                                tool,
                                input,
                                at_most_s: CALLED_WITHIN_S,
                                by,
                            };
                            host.link.call_service(host.thread, call).await
                        }
                    };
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
    for it in all {
        let host = Host::new(link.clone(), thread.id, &it);
        let glance = it.glance(&thread, |ask| host.answer(ask)).await;
        let glance = glance.unwrap_or_else(|why| {
            tracing::warn!(meh.panel = it.id, "couldn't glance: {why}");
            None
        });
        plugins.push(Plugin {
            id: it.id.clone(),
            name: it.is.panel.name.clone(),
            icon: it.is.panel.icon.clone(),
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

fn in_services(may: &May) -> String {
    let places = may.ask.iter().map(|to| match service_name(to) {
        "GitHub" => "on GitHub".to_owned(),
        name => format!("in {name}"),
    });
    in_words(&places.collect::<Vec<_>>())
}

const RUNS: &str = "It gives your agents a program. That runs on the thread's device, and can do anything you can.";

pub fn to_agree_to(it: &Extension) -> String {
    let may = what_it_may(&it.is.may, it.program.is_some());
    let may = format!("It runs in the app, beside every thread, on all your computers. {may}");
    let runs = it.program.as_ref().map(Program::words);
    [Some(may), runs]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("\n\n")
}

pub fn what_it_may(may: &May, runs: bool) -> String {
    let reads = match &may.read {
        Reads::All(true) => Some("read any file in a thread's folder".to_owned()),
        Reads::Under(places) if may.read.is_any() => {
            Some(format!("read {} in a thread's folder", in_words(places)))
        }
        _ => None,
    };
    let (sees, asks) = (may.changes, !may.ask.is_empty());
    let services = services(may);
    let all = [
        reads,
        sees.then(|| "see what a thread changed".to_owned()),
        asks.then(|| format!("read what you can see {}", in_services(may))),
        may.say
            .then(|| "message a thread or start one when you click".to_owned()),
    ];
    let all: Vec<_> = all.into_iter().flatten().collect();
    let can = match (runs, all.is_empty()) {
        (true, true) => return RUNS.to_owned(),
        (false, true) => return "It can't read or change anything.".to_owned(),
        (true, false) => format!("{RUNS} It can {}.", in_words(&all)),
        (false, false) => format!("It can {}.", in_words(&all)),
    };
    if asks && (sees || may.read.is_any()) {
        format!("{can} It could send what it reads here to {services}.")
    } else {
        can
    }
}

type Kept = (Package, Option<Arc<Extension>>);

#[derive(Default)]
pub struct Loaded(RefCell<BTreeMap<String, Kept>>);

impl Loaded {
    fn all(&self, kept: &BTreeMap<String, Package>) -> Vec<Arc<Extension>> {
        let mut loaded = self.0.borrow_mut();
        loaded.retain(|id, (package, _)| kept.get(id) == Some(package));
        for (id, package) in kept {
            loaded.entry(id.clone()).or_insert_with(|| {
                let it = Extension::own(package);
                let it = it.inspect_err(|why| {
                    tracing::warn!(meh.panel = name_of(id), "couldn't load it: {why}");
                });
                (package.clone(), it.ok().map(Arc::new))
            });
        }
        let all = loaded.values();
        all.filter_map(|(_, it)| it.clone()).collect()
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
    use meh_proto::extension::GITHUB;

    #[test]
    fn what_one_may_do_reads_as_a_sentence() {
        let may = |read, changes, say| {
            let may = May {
                read: Reads::All(read),
                changes,
                say,
                ..May::default()
            };
            what_it_may(&may, false)
        };
        assert_eq!(
            may(false, false, false),
            "It can't read or change anything."
        );
        assert_eq!(may(false, true, false), "It can see what a thread changed.");
        assert_eq!(
            may(true, true, true),
            "It can read any file in a thread's folder, see what a thread changed and message a thread or \
             start one when you click."
        );
        let asks = May {
            ask: vec![GITHUB.to_owned()],
            say: true,
            ..May::default()
        };
        assert_eq!(
            what_it_may(&asks, false),
            "It can read what you can see on GitHub and message a thread or start one when you click."
        );
        let sentry = May {
            ask: vec!["mcp.sentry.dev".to_owned(), "mcp.acme.dev".to_owned()],
            ..May::default()
        };
        assert_eq!(
            what_it_may(&sentry, false),
            "It can read what you can see in Sentry and in mcp.acme.dev."
        );
        let both = May {
            read: Reads::Under(vec!["coverage/".into(), "lcov.info".into()]),
            say: false,
            ..asks
        };
        assert_eq!(
            what_it_may(&both, false),
            "It can read coverage/ and lcov.info in a thread's folder and read what you can see on \
             GitHub. It could send what it reads here to GitHub."
        );
    }

    #[test]
    fn what_it_runs_comes_first_and_the_command_is_what_you_agree_to() {
        assert_eq!(what_it_may(&May::default(), true), RUNS);
        let says = May {
            say: true,
            ..May::default()
        };
        assert_eq!(
            what_it_may(&says, true),
            format!("{RUNS} It can message a thread or start one when you click.")
        );
        let offers = meh_extensions::offered().iter();
        let browser = offers.map(|it| &it.it).find(|it| it.program.is_some());
        let agree = to_agree_to(browser.unwrap());
        let (runs, command) = agree.split_once("\n\n").unwrap();
        assert!(
            runs.starts_with("It runs in the app") && runs.ends_with(RUNS),
            "{runs}"
        );
        assert_eq!(command, "node server.mjs npx -y @playwright/mcp@0.0.88");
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
        assert_eq!(loaded.all(&kept)[0].is.panel.name, "Two");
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
