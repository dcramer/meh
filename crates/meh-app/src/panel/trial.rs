use super::{
    extensions::{Known, Rehearsed, rehearse, services, to_agree_to},
    permissions::Permissions,
};
use crate::{
    logos::Assets,
    look::look,
    over::then,
    shell::Shell,
    ui::{self, Weight, mono, sentence},
};
use gpui_kit::*;
use meh_client::{
    connectors,
    link::Link,
    tabs::{Key, Tab},
};
use meh_extensions::Extension;
use meh_link::{api::ThreadCommand, client::ClientError, shared::Op};
use meh_proto::{
    extension::{CODE, MANIFEST, Package, Program, SERVERS, Tried},
    folder::{Found, Look, Watched},
    id::ThreadId,
    thread::Trying,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Default)]
pub struct Trial {
    of: Option<Trying>,
    pub files: Vec<Watched>,
    package: Option<Package>,
    pub it: Option<Arc<Extension>>,
    trouble: Option<String>,
}

impl Trial {
    pub fn is_on(&self) -> bool {
        self.of.is_some()
    }

    pub fn is_loading(&self) -> bool {
        self.of.is_some() && self.it.is_none() && self.trouble.is_none()
    }
}

type Read = (Vec<Watched>, Result<Package, String>);

struct Went {
    files: Vec<Watched>,
    package: Option<Package>,
    it: Option<Arc<Extension>>,
    drew: Result<String, String>,
    waits: bool,
    watched: Vec<Watched>,
}

type Before = Option<(Package, Arc<Extension>)>;

pub type Agreed = BTreeMap<(ThreadId, u64), BTreeSet<String>>;

async fn go(
    link: Link,
    folder: String,
    thread: Known,
    before: Before,
    may_ask: BTreeSet<String>,
    ready: BTreeSet<String>,
) -> Result<Went, ClientError> {
    let (files, package) = read(link.clone(), thread.id, folder).await?;
    let loaded = package.as_ref().map_err(Clone::clone);
    let loaded = loaded.and_then(|package| match before {
        Some((was, it)) if was == *package && !it.waits() => Ok(it),
        _ => load(package, may_ask).map(Arc::new),
    });
    let package = package.ok();
    Ok(match loaded {
        Ok(it) if it.waits() || !it.is.may.ask.iter().all(|to| ready.contains(to)) => Went {
            files,
            package,
            it: Some(it),
            drew: Ok(String::new()),
            waits: true,
            watched: vec![],
        },
        Ok(it) => {
            let Rehearsed { drew, watched } = rehearse(link, &it, thread).await;
            Went {
                files,
                package,
                it: Some(it),
                drew,
                waits: false,
                watched,
            }
        }
        Err(why) => Went {
            files,
            package,
            it: None,
            drew: Err(why),
            waits: false,
            watched: vec![],
        },
    })
}

async fn read(link: Link, thread: ThreadId, folder: String) -> Result<Read, ClientError> {
    let mut files = vec![];
    let mut text = async |file: &str| -> Result<Result<Arc<str>, String>, ClientError> {
        let look = Look::Read {
            path: format!("{folder}/{file}"),
        };
        let seen = link.look(thread, look.clone()).await?;
        files.push(Watched {
            look,
            stamp: seen.stamp,
        });
        Ok(match seen.found {
            Found::Answer(found) => found["text"]
                .as_str()
                .map(Arc::from)
                .ok_or_else(|| format!("{file} isn't text, or it's too big")),
            Found::Failed(why) => Err(format!("{file}: {why}")),
            Found::Gone => Err("its folder is gone".to_owned()),
        })
    };
    let (manifest, code) = (text(MANIFEST).await?, text(CODE).await?);
    let mut its = BTreeMap::new();
    if let Ok(servers) = text(SERVERS).await? {
        if let Ok(program) = Program::read(&servers) {
            for file in program.files() {
                if let Ok(found) = text(file).await? {
                    its.insert(file.to_owned(), found);
                }
            }
        }
        its.insert(SERVERS.to_owned(), servers);
    }
    let package = manifest.and_then(|manifest| {
        Ok(Package {
            files: its,
            ..Package::new(manifest, code?)
        })
    });
    Ok((files, package))
}

fn load(package: &Package, may_ask: BTreeSet<String>) -> Result<Extension, String> {
    let it = Extension::tried(package, may_ask)?;
    let icon = &it.is.panel.icon;
    let has_icon = Assets.load(&format!("icons/{icon}.svg"));
    if !matches!(has_icon, Ok(Some(_))) {
        return Err(format!("plugin.json: Lucide has no icon called {icon}"));
    }
    Ok(it)
}

impl Shell {
    pub fn follow_trial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let threads = &self.hub.read(cx).index.threads;
        let listed = self.side.thread.and_then(|thread| threads.get(&thread));
        let now = listed.and_then(|listed| listed.summary.trying.clone());
        if self.side.trial.of == now {
            return;
        }
        let was_on = self.side.trial.is_on();
        self.side.trial = Trial {
            of: now,
            ..Trial::default()
        };
        if self.side.trial.is_on() {
            self.load_trial(window, cx);
        } else if was_on {
            self.draw_extensions_again(window, cx);
        }
    }

    pub fn load_trial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(thread), Some(link), Some(of)) =
            (self.side.thread, self.link(cx), self.side.trial.of.clone())
        else {
            return;
        };
        let Some(known) = self.known(thread, cx) else {
            return;
        };
        let trial = &self.side.trial;
        let before = trial.package.clone().zip(trial.it.clone());
        let before = before.filter(|_| trial.trouble.is_none());
        let may_ask = self.agreed.get(&(thread, of.since)).cloned();
        let may_ask = may_ask.unwrap_or_default();
        let index = &self.hub.read(cx).index;
        let project = index.threads.get(&thread).map(|it| it.project);
        let ready = project.map(|project| connectors::ready(index, project));
        let going = go(
            link.clone(),
            of.folder.clone(),
            known,
            before,
            may_ask,
            ready.unwrap_or_default(),
        );
        let asked = link.run(going);
        self.ask_either(asked, window, cx, move |shell, went, window, cx| {
            if shell.side.thread != Some(thread) || shell.side.trial.of.as_ref() != Some(&of) {
                return;
            }
            let Ok(went) = went else { return };
            let read = went.files.iter().chain(&went.watched).cloned().collect();
            let waits = went.it.as_ref().filter(|_| went.waits);
            let waits_for = waits.map(|it| services(&it.is.may));
            let (drew, problem) = match went.drew {
                Ok(_) if waits_for.is_some() => (None, None),
                Ok(drew) => (Some(drew), None),
                Err(why) => (None, Some(why)),
            };
            let trial = &mut shell.side.trial;
            trial.files = went.files;
            trial.package = went.package;
            trial.trouble.clone_from(&problem);
            if problem.is_none() || trial.it.is_none() {
                trial.it = went.it.or(trial.it.take());
            }
            if let Some(it) = &trial.it {
                let tab = Tab {
                    key: Key::Tool(it.id.clone()),
                    name: it.is.panel.name.clone(),
                    icon: it.is.panel.icon.clone(),
                    news: true,
                };
                shell.side.tabs.tries(tab, of.since);
                shell.keep_tabs(cx);
            }
            if shell.shows_the_last_good_one() {
                shell.side.watched = went.watched;
            }
            shell.draw_extensions_again(window, cx);
            let tried = Tried {
                read,
                problem,
                drew,
                waits_for,
            };
            shell.say_how_it_went(thread, tried, window, cx);
        });
    }

    fn is_trial_shown(&self) -> bool {
        let tried = self.side.trial.it.as_ref();
        tried.is_some_and(|it| self.side.tool().as_ref() == Some(&it.id))
    }

    pub fn trial_waits(&self) -> Option<String> {
        let it = self.side.trial.it.as_ref()?;
        (self.is_trial_shown() && it.waits()).then(|| services(&it.is.may))
    }

    fn let_it_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let trial = &self.side.trial;
        let (Some(thread), Some(of), Some(it)) = (self.side.thread, &trial.of, &trial.it) else {
            return;
        };
        let to = it.is.may.ask.iter().cloned().collect();
        self.agreed.insert((thread, of.since), to);
        self.load_trial(window, cx);
    }

    pub fn has_trial_trouble(&self) -> bool {
        self.side.trial.trouble.is_some() && self.is_trial_shown()
    }

    pub fn shows_the_last_good_one(&self) -> bool {
        self.has_trial_trouble() && self.side.view.is_some()
    }

    fn say_how_it_went(
        &mut self,
        thread: ThreadId,
        tried: Tried,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let said = link
            .clone()
            .run(async move { link.say_tried(thread, tried).await });
        self.ask_either(said, window, cx, |_, said, _, _| {
            if let Err(why) = said {
                tracing::warn!("couldn't say how an extension went: {why}");
            }
        });
    }

    pub fn render_trial(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let trial = &self.side.trial;
        if !self.is_trial_shown() {
            return None;
        }
        let trouble = trial.trouble.as_deref().map(|why| {
            mono(sentence(why))
                .text_size(px(12.))
                .text_color(look(cx).failed)
                .min_w_0()
        });
        let is_fine = trouble.is_none();
        let stop = ui::button("stop-trying", "Stop", Weight::Quiet, cx)
            .on_click(cx.listener(|shell, _, _, cx| shell.stop_trying(cx)));
        let keep = ui::button("keep-extension", "Keep it", Weight::Main, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.ask_to_keep(window, cx)));
        let waits = self.trial_waits();
        let agree = waits.is_some().then(|| {
            ui::button("let-it-ask", "Let it", Weight::Main, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.let_it_ask(window, cx)))
        });
        let can_keep = is_fine && waits.is_none() && self.side.missing.is_none();
        let row = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(ui::quiet("Only in this thread", cx).flex_1().min_w_0())
            .child(stop)
            .children(agree)
            .children(can_keep.then_some(keep));
        let strip = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(6.))
            .px(px(16.))
            .pb(px(12.))
            .child(row)
            .children(trouble);
        Some(strip.into_any_element())
    }

    fn stop_trying(&mut self, cx: &mut Context<Self>) {
        if let Some(thread) = self.side.thread {
            self.tell(thread, ThreadCommand::StopTrying, cx);
        }
    }

    fn ask_to_keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let trial = &self.side.trial;
        let (Some(it), Some(package)) = (trial.it.clone(), trial.package.clone()) else {
            return;
        };
        let name = it.is.panel.name.clone();
        if !package.fits() {
            let most = format!("It can be {} KB at most.", Package::LARGEST / 1024);
            return self.failed(format!("{name} is too big to keep"), &most, cx);
        }
        let state = &self.hub.read(cx).index.state;
        let (title, button) = if state.extensions.contains_key(&it.id) {
            (format!("Replace {name}?"), "Replace it")
        } else {
            (format!("Keep {name}?"), "Keep it")
        };
        let (text, commands) = to_agree_to(&it);
        let id = it.id.clone();
        let keep = then(move |shell: &mut Self, _, cx| {
            shell.keep_extension(id.clone(), package.clone(), cx);
            shell.stop_trying(cx);
        });
        let asks = match self.extension(&it.id, cx) {
            Some(had) => Permissions::since(&it, &had),
            None => Permissions::of(&it),
        };
        self.confirm_with(title, text, commands, button, keep, window, cx);
        self.shows_permissions(vec![asks]);
    }

    pub fn keep_extension(&self, id: String, package: Package, cx: &mut Context<Self>) {
        let on = Op::Extension {
            id: id.clone(),
            on: true,
        };
        let package = Some(package);
        let kept = Op::ExtensionKept { id, package };
        self.hub
            .update(cx, |hub, cx| hub.change(vec![kept, on], cx));
    }
}
