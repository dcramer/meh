mod config;
mod strip;
mod wall;

use meh_proto::{
    event::PullRequest,
    extension::{self, CODE, GITHUB, May, Notes, Package, Program},
    folder::Look,
    id::ThreadId,
    ui::View,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    future::Future,
    sync::{Arc, LazyLock, Mutex},
};
use wall::{Now, Wall};

pub const API: u32 = 1;
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Panel {
    pub name: String,
    pub icon: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Ours {
    pub api: u32,
    #[serde(default)]
    pub panel: Option<Panel>,
    #[serde(default)]
    pub screens: Option<Panel>,
    #[serde(default)]
    pub opens: Option<String>,
    #[serde(default)]
    pub may: May,
}

impl Ours {
    pub fn shown_as(&self) -> &Panel {
        static NEITHER: LazyLock<Panel> = LazyLock::new(Panel::default);
        let either = self.panel.as_ref().or(self.screens.as_ref());
        either.unwrap_or(&NEITHER)
    }
}

#[derive(Deserialize)]
struct Clients {
    #[serde(rename = "tools.meh")]
    meh: Ours,
}

#[derive(Deserialize)]
struct Manifest {
    name: String,
    description: String,
    extensions: Clients,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Ask {
    Look(Look),
    Outside(Outside),
    Say(Say),
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "look", rename_all = "snake_case")]
pub enum Outside {
    Ask {
        url: String,
    },
    Call {
        service: String,
        tool: String,
        #[serde(default)]
        input: serde_json::Map<String, Value>,
    },
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "look", rename_all = "snake_case")]
pub enum Say {
    Send {
        text: String,
    },
    Start {
        title: String,
        text: String,
        #[serde(default)]
        keep: Value,
    },
    Keep {
        #[serde(default)]
        keep: Value,
    },
    Choose {
        #[serde(default)]
        choice: Value,
    },
}

fn host(url: &str) -> Option<&str> {
    url.strip_prefix("https://")?.split(['/', '?', '#']).next()
}

impl Ask {
    fn is_allowed(&self, may: &May) -> bool {
        match self {
            Self::Look(look) => may.looks(look),
            Self::Outside(Outside::Ask { url }) => host(url).is_some_and(|host| may.asks(host)),
            Self::Say(Say::Send { .. } | Say::Start { .. }) => may.say,
            Self::Outside(Outside::Call { service, .. }) => may.asks(service),
            Self::Say(Say::Keep { .. } | Say::Choose { .. }) => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Thread {
    pub id: ThreadId,
    pub title: String,
    pub project: String,
    pub is_chat: bool,
    pub pull_request: Option<PullRequest>,
    #[serde(skip)]
    pub github: Option<GitHub>,
    #[serde(skip)]
    pub notes: Notes,
    #[serde(skip)]
    pub choices: Notes,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GitHub {
    pub repository: String,
    pub me: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum Call {
    Glance,
    Panel {
        at: Value,
    },
    Act {
        does: String,
        about: Value,
        at: Value,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Glance {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub says: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub more: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<(u32, u32)>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<u32>,
    pub failed: bool,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Drawn {
    #[serde(flatten)]
    pub view: View,
    #[serde(default)]
    pub up: Value,
}

#[derive(Serialize)]
struct Asked<'a> {
    #[serde(flatten)]
    call: &'a Call,
    asks: bool,
    thread: Its<'a>,
}

#[derive(Serialize)]
struct Its<'a> {
    #[serde(flatten)]
    thread: &'a Thread,
    github: Option<GitHub>,
    kept: Option<&'a Value>,
    chosen: Option<&'a Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Trial {
    pub may_ask: BTreeSet<String>,
}

pub struct Extension {
    pub id: String,
    pub about: String,
    pub is: Ours,
    pub mark: String,
    pub program: Option<Program>,
    pub trial: Option<Trial>,
    code: String,
    wall: Mutex<Option<Wall>>,
}

impl Extension {
    pub fn read(package: &Package) -> Result<Self, String> {
        let it: Manifest = serde_json::from_str(&package.manifest)
            .map_err(|error| format!("plugin.json can't be read: {error}"))?;
        if it.extensions.meh.api > API {
            return Err("it's made for a newer meh".to_owned());
        }
        Ok(Self {
            id: it.name,
            about: it.description,
            is: it.extensions.meh,
            mark: package.mark(),
            program: package.program()?,
            trial: None,
            code: strip::without_types(&package.code)?,
            wall: Mutex::default(),
        })
    }

    pub fn own(package: &Package) -> Result<Self, String> {
        let it = Self::read(package)?;
        if !extension::is_name(&it.id) {
            return Err(
                "plugin.json: name can only have lowercase letters, digits and hyphens".to_owned(),
            );
        }
        let both = [("panel", &it.is.panel), ("screens", &it.is.screens)];
        if let Some((what, _)) = both
            .iter()
            .find(|(_, its)| its.as_ref().is_some_and(|its| its.name.trim().is_empty()))
        {
            return Err(format!("plugin.json: {what} needs a name"));
        }
        if it.is.panel.is_none() && it.is.screens.is_none() {
            return Err("plugin.json: it needs a panel, or screens".to_owned());
        }
        if it.is.screens.is_some() && it.program.is_none() {
            return Err("plugin.json: screens needs a server in mcp.json".to_owned());
        }
        if let Some(host) = it.is.may.ask.iter().find(|host| !extension::is_host(host)) {
            return Err(format!(
                "plugin.json: ask takes hosts, such as {GITHUB}, not {host}"
            ));
        }
        Ok(Self {
            id: extension::own_id(&it.id),
            ..it
        })
    }

    pub fn tried(package: &Package, may_ask: BTreeSet<String>) -> Result<Self, String> {
        Ok(Self {
            trial: Some(Trial { may_ask }),
            ..Self::own(package)?
        })
    }

    pub fn waits(&self) -> bool {
        let trial = self.trial.as_ref();
        trial.is_some_and(|trial| !self.is.may.ask.iter().all(|to| trial.may_ask.contains(to)))
    }

    pub async fn glance<F>(
        &self,
        thread: &Thread,
        host: impl Fn(Ask) -> F,
    ) -> Result<Option<Glance>, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        if self.is.panel.is_none() {
            return Ok(None);
        }
        self.run(thread, &Call::Glance, host).await
    }

    pub async fn panel<F>(
        &self,
        thread: &Thread,
        call: &Call,
        host: impl Fn(Ask) -> F,
    ) -> Result<Drawn, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        if self.is.panel.is_none() {
            return Ok(Drawn {
                view: View::Nothing {
                    title: "Nothing open yet".to_owned(),
                    text: "What it opens gets a panel of its own.".to_owned(),
                },
                up: Value::Null,
            });
        }
        self.run(thread, call, host).await
    }

    async fn run<T: DeserializeOwned, F>(
        &self,
        thread: &Thread,
        call: &Call,
        host: impl Fn(Ask) -> F,
    ) -> Result<T, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let ready = self.wall.lock().unwrap().take();
        let mut wall = match ready {
            Some(wall) => wall,
            None => Wall::around(&self.code)?,
        };
        let asks = !self.is.may.ask.is_empty();
        let github = thread.github.clone().map(|github| GitHub {
            me: github.me.filter(|_| self.is.may.asks(GITHUB)),
            ..github
        });
        let thread = Its {
            thread,
            github,
            kept: thread.notes.get(&self.id),
            chosen: thread.choices.get(&self.id),
        };
        let asked = Asked { call, asks, thread };
        let mut now = wall.call(&asked)?;
        loop {
            let asks = match now {
                Now::Said(words) => {
                    *self.wall.lock().unwrap() = Some(wall);
                    return serde_json::from_str(&words)
                        .map_err(|error| format!("meh can't show what it returned: {error}"));
                }
                Now::Failed(why) => {
                    *self.wall.lock().unwrap() = Some(wall);
                    return Err(why);
                }
                Now::Asks(asks) if asks.is_empty() => {
                    return Err("It never finished.".to_owned());
                }
                Now::Asks(asks) => asks,
            };
            let mut more = vec![];
            let mut ended = None;
            for ask in asks {
                let answer = self.answer(call, &ask.words, &host).await;
                match wall.answer(ask.id, answer)? {
                    Now::Asks(asks) => more.extend(asks),
                    done => ended = Some(done),
                }
            }
            now = ended.unwrap_or(Now::Asks(more));
        }
    }

    async fn answer<F>(
        &self,
        call: &Call,
        words: &str,
        host: &impl Fn(Ask) -> F,
    ) -> Result<Value, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let ask: Ask = serde_json::from_str(words).map_err(|_| "this meh can't do that")?;
        if !ask.is_allowed(&self.is.may) {
            return Err(format!(
                "{} didn't say in plugin.json that it does that",
                self.id
            ));
        }
        if matches!(ask, Ask::Outside(_)) && self.waits() {
            return Err("nobody has agreed to that yet".to_owned());
        }
        let is_clicked = matches!(call, Call::Act { .. });
        if matches!(ask, Ask::Say(_)) && !is_clicked {
            return Err("only a click can do that".to_owned());
        }
        host(ask).await
    }
}

macro_rules! packages {
    ($($folder:literal $([$($file:literal),*])?),*) => {
        [$({
            let mut package = Package::new(
                include_str!(concat!("../", $folder, "/plugin.json")),
                "",
            );
            $($(
                let text = include_str!(concat!("../", $folder, "/", $file)).into();
                package.files.insert($file.to_owned(), text);
            )*)?
            package.code = package.files.remove(CODE).unwrap_or_default();
            package
        }),*]
    };
}

pub fn ours() -> &'static [Arc<Extension>] {
    static OURS: LazyLock<Vec<Arc<Extension>>> = LazyLock::new(|| {
        let read = |package: Package| Extension::read(&package).map(Arc::new);
        let all = packages![
            "extensions/changes"["tools.meh/main.ts"],
            "extensions/files"["tools.meh/main.ts"]
        ];
        let all = all.into_iter().map(read);
        all.collect::<Result<_, _>>().expect("a test reads ours")
    });
    &OURS
}

pub struct Offer {
    pub it: Extension,
    pub package: Package,
}

pub fn offered() -> &'static [Offer] {
    static OFFERED: LazyLock<Vec<Offer>> = LazyLock::new(|| {
        let read = |package: Package| {
            let it = Extension::own(&package)?;
            Ok(Offer { it, package })
        };
        let all = packages![
            "examples/browser" ["mcp.json", "server.mjs"],
            "examples/issues" ["tools.meh/main.ts"],
            "examples/errors" ["tools.meh/main.ts"]
        ];
        let all = all.into_iter().map(read);
        all.collect::<Result<_, String>>()
            .expect("a test reads what's offered")
    });
    &OFFERED
}

#[cfg(test)]
mod tests;
