mod config;
mod strip;
mod wall;

use meh_proto::{
    event::PullRequest,
    extension::{self, API, Brings, CODE, Notes, Ours, Package, Program, Scopes, Service},
    folder::Look,
    id::{ProjectId, ThreadId},
    thread::State,
    ui::View,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    future::Future,
    sync::{Arc, LazyLock, Mutex},
};
use wall::{Now, Wall};

const MOST_ASKED: usize = 1024;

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
    List(List),
    Say(Say),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(tag = "look", rename_all = "snake_case")]
pub enum List {
    Threads,
    Subthreads,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ThreadInList {
    pub id: ThreadId,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<ThreadId>,
    pub state: State,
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

impl Ask {
    fn reaches_an_agent(&self) -> bool {
        matches!(self, Self::Say(Say::Send { .. } | Say::Start { .. }))
    }

    fn is_allowed(&self, scopes: &Scopes) -> bool {
        match self {
            Self::Look(look) => scopes.looks(look),
            Self::List(_) => scopes.threads,
            Self::Say(Say::Send { .. } | Say::Start { .. }) => scopes.say,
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
    pub github: Option<GitHub>,
    #[serde(skip)]
    pub notes: Notes,
    #[serde(skip)]
    pub choices: Notes,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GitHub {
    pub repository: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "call", rename_all = "snake_case")]
pub enum Call {
    Glance,
    Panel {
        at: Value,
    },
    Page {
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
    #[serde(flatten)]
    of: Of<'a>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Of<'a> {
    Thread(Its<'a>),
    Project(&'a Project),
}

#[derive(Serialize)]
struct Its<'a> {
    #[serde(flatten)]
    thread: &'a Thread,
    kept: Option<&'a Value>,
    chosen: Option<&'a Value>,
}

#[derive(Default)]
struct SoFar {
    asked: usize,
    has_told_an_agent: bool,
}

pub struct Extension {
    pub id: String,
    pub about: String,
    pub is: Ours,
    pub mark: String,
    pub program: Option<Program>,
    pub service: Option<Service>,
    pub brings: Brings,
    pub is_tried: bool,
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
            service: package.service()?,
            brings: package.brings(),
            is_tried: false,
            code: strip::without_types(&package.code)?,
            wall: Mutex::default(),
        })
    }

    pub fn kept(id: &str, package: &Package) -> Result<Self, String> {
        let id = id.to_owned();
        Ok(Self {
            id,
            ..Self::own(package)?
        })
    }

    pub fn own(package: &Package) -> Result<Self, String> {
        let it = Self::read(package)?;
        if !extension::is_name(&it.id) {
            return Err(
                "plugin.json: name can only have lowercase letters, digits and hyphens".to_owned(),
            );
        }
        let all = [
            ("panel", &it.is.panel),
            ("page", &it.is.page),
            ("screens", &it.is.screens),
        ];
        if let Some((what, _)) = all
            .iter()
            .find(|(_, its)| its.as_ref().is_some_and(|its| its.name.trim().is_empty()))
        {
            return Err(format!("plugin.json: {what} needs a name"));
        }
        if it.brings.is_nothing() && it.is.account.is_none() {
            return Err("plugin.json: it needs a panel, a page, screens or a server".to_owned());
        }
        if it.is.shown_as().name.trim().is_empty() {
            return Err("plugin.json: it needs a name in tools.meh".to_owned());
        }
        if it.is.screens.is_some() && it.program.is_none() {
            return Err("plugin.json: screens needs a server in mcp.json".to_owned());
        }
        Ok(Self {
            id: extension::own_id(&it.id),
            ..it
        })
    }

    pub fn tried(package: &Package) -> Result<Self, String> {
        package.is_all_known()?;
        Ok(Self {
            is_tried: true,
            ..Self::own(package)?
        })
    }

    pub fn is_only_a_page(&self) -> bool {
        self.is.panel.is_none() && self.is.page.is_some()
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
        let of = Of::Thread(self.its(thread));
        self.run(of, &Call::Glance, host).await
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
        let of = Of::Thread(self.its(thread));
        self.draw(of, call, host).await
    }

    pub async fn page<F>(
        &self,
        project: &Project,
        at: Value,
        host: impl Fn(Ask) -> F,
    ) -> Result<Drawn, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let of = Of::Project(project);
        let drawn = self.draw(of, &Call::Page { at }, host).await?;
        if drawn.view.has_actions() {
            return Err("a page can't have buttons with an action, only a panel can".to_owned());
        }
        Ok(drawn)
    }

    async fn draw<F>(
        &self,
        of: Of<'_>,
        call: &Call,
        host: impl Fn(Ask) -> F,
    ) -> Result<Drawn, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let drawn: Drawn = self.run(of, call, host).await?;
        if drawn.view.is_only_for_meh() {
            return Err("an extension can't open a page or a terminal".to_owned());
        }
        Ok(drawn)
    }

    fn its<'a>(&self, thread: &'a Thread) -> Its<'a> {
        Its {
            thread,
            kept: thread.notes.get(&self.id),
            chosen: thread.choices.get(&self.id),
        }
    }

    async fn run<T: DeserializeOwned, F>(
        &self,
        of: Of<'_>,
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
        let asked = Asked { call, of };
        let mut now = wall.call(&asked)?;
        let mut so_far = SoFar::default();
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
                so_far.asked += 1;
                if so_far.asked > MOST_ASKED {
                    return Err("It asked for too much, so meh stopped it.".to_owned());
                }
                let answer = self.answer(call, &ask.words, &mut so_far, &host).await;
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
        so_far: &mut SoFar,
        host: &impl Fn(Ask) -> F,
    ) -> Result<Value, String>
    where
        F: Future<Output = Result<Value, String>>,
    {
        let ask: Ask = serde_json::from_str(words).map_err(|_| "this meh can't do that")?;
        if !ask.is_allowed(&self.is.scopes) {
            return Err(format!(
                "{} didn't say in plugin.json that it does that",
                self.id
            ));
        }
        let is_about_it = match ask {
            Ask::List(List::Threads) => matches!(call, Call::Page { .. }),
            Ask::List(List::Subthreads) => matches!(call, Call::Panel { .. } | Call::Act { .. }),
            Ask::Look(_) | Ask::Say(_) => !matches!(call, Call::Page { .. }),
        };
        if !is_about_it {
            return Err("it can't ask for that here".to_owned());
        }
        let is_clicked = matches!(call, Call::Act { .. });
        if matches!(ask, Ask::Say(_)) && !is_clicked {
            return Err("only a click can do that".to_owned());
        }
        if ask.reaches_an_agent() && std::mem::replace(&mut so_far.has_told_an_agent, true) {
            return Err("a click can send one message, or start one thread".to_owned());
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
            "extensions/files"["tools.meh/main.ts"],
            "extensions/graph"["tools.meh/main.ts"]
        ];
        let all = all.into_iter().map(read);
        all.collect::<Result<_, _>>().expect("a test reads ours")
    });
    &OURS
}

#[cfg(test)]
mod tests;
