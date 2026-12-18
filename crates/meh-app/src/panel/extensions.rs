use crate::shell::Shell;
use gpui_kit::App;
use meh_client::link::Link;
pub use meh_extensions::Thread as Known;
use meh_extensions::{Ask, Call, Extension, Say, ours};
use meh_proto::{
    folder::{Found, Watched},
    id::ThreadId,
    ui::{Glance, Tab as Plugin, View},
};
use serde_json::Value;
use std::{
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Trail {
    watched: Vec<Watched>,
    said: Vec<String>,
    gone: bool,
}

#[derive(Clone)]
struct Host {
    link: Link,
    thread: ThreadId,
    trail: Arc<Mutex<Trail>>,
}

type Answering = Pin<Box<dyn Future<Output = Result<Value, String>> + Send>>;

impl Host {
    fn new(link: Link, thread: ThreadId) -> Self {
        Self {
            link,
            thread,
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
                Ask::Say(Say::Send { text }) => {
                    host.trail.lock().unwrap().said.push(text);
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
    pub said: Vec<String>,
}

pub async fn draw(link: Link, it: &Extension, thread: Known, call: Call) -> Drawn {
    let host = Host::new(link, thread.id);
    let drawn = it.panel(&thread, &call, |ask| host.answer(ask)).await;
    settle(drawn, host.left())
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
    View::Nothing {
        title: "No folder".into(),
        text: "It's been cleaned up. Send a message to bring it back.".into(),
    }
}

pub async fn glances(
    link: Link,
    all: Vec<&'static Extension>,
    thread: Known,
) -> (Vec<Plugin>, Vec<Watched>) {
    let host = Host::new(link, thread.id);
    let mut plugins = vec![];
    for it in all {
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
    }
    (plugins, host.left().watched)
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
    pub fn extensions(&self, cx: &App) -> Vec<&'static Extension> {
        let off = &self.hub.read(cx).index.state.extensions_off;
        let ours = ours().iter();
        ours.filter(|it| !off.contains(&it.id)).collect()
    }

    pub fn known(&self, thread: ThreadId, cx: &App) -> Option<Known> {
        let listed = self.hub.read(cx).index.threads.get(&thread)?;
        Some(Known {
            id: thread,
            title: listed.summary.title.clone(),
            pull_request: listed.summary.pr.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
