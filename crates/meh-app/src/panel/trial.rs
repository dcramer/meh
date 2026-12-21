use super::{
    extensions::{Known, Lists, Rehearsed, rehearse, to_agree_to, to_let_run},
    permissions::Permissions,
};
use crate::{
    look::look,
    over::then,
    shell::Shell,
    ui::{self, Weight, mono, sentence},
};
use gpui_kit::*;
use meh_client::{
    link::Link,
    tabs::{Key, Tab},
};
use meh_extensions::Extension;
use meh_link::{
    api::{
        extensions::{AddExtension, ExtensionFrom},
        threads::{LetTrialRun, LookInFolder, SayTried, StopTrial},
    },
    client::ClientError,
};
use meh_proto::{
    extension::{InFolder, Package, Tried},
    folder::Watched,
    id::ThreadId,
    thread::Trying,
};
use std::sync::Arc;

#[derive(Default)]
pub struct Trial {
    of: Option<Trying>,
    pub files: Vec<Watched>,
    package: Option<Package>,
    pub it: Option<Arc<Extension>>,
    trouble: Option<String>,
    is_being_kept: bool,
}

impl Trial {
    pub fn is_on(&self) -> bool {
        self.of.is_some()
    }

    pub fn is_loading(&self) -> bool {
        self.of.is_some() && self.it.is_none() && self.trouble.is_none()
    }
}

struct Went {
    files: Vec<Watched>,
    package: Option<Package>,
    it: Option<Arc<Extension>>,
    drew: Result<String, String>,
    watched: Vec<Watched>,
}

type Before = Option<(Package, Arc<Extension>)>;

async fn go(
    link: Link,
    folder: String,
    thread: Known,
    lists: Lists,
    before: Before,
) -> Result<Went, ClientError> {
    let mut found = InFolder::look(&folder, |look| {
        let thread = thread.id;
        link.ask(LookInFolder { thread, look })
    })
    .await?;
    let (files, package) = (std::mem::take(&mut found.read), found.package());
    let loaded = package.as_ref().map_err(Clone::clone);
    let loaded = loaded.and_then(|package| match before {
        Some((was, it)) if was == *package => Ok(it),
        _ => load(package).map(Arc::new),
    });
    let package = package.ok();
    Ok(match loaded {
        Ok(it) => {
            let Rehearsed { drew, watched } = rehearse(link, &it, thread, lists).await;
            Went {
                files,
                package,
                it: Some(it),
                drew,
                watched,
            }
        }
        Err(why) => Went {
            files,
            package,
            it: None,
            drew: Err(why),
            watched: vec![],
        },
    })
}

fn load(package: &Package) -> Result<Extension, String> {
    let it = Extension::tried(package)?;
    let icons = [&it.is.shown_as().icon, &it.is.tab().icon];
    if let Some(icon) = icons.iter().find(|icon| !ui::has_icon(icon)) {
        return Err(format!("plugin.json: Lucide has no icon called {icon}"));
    }
    Ok(it)
}

impl Shell {
    pub fn follow_trial(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let threads = &self.hub.read(cx).index.threads;
        let listed = self.side.thread.and_then(|thread| threads.get(&thread));
        let now = listed.and_then(|listed| listed.summary.trying.clone());
        let is_the_same = match (&self.side.trial.of, &now) {
            (Some(was), Some(now)) => was.is_the_same_try(now),
            (was, now) => was.is_none() && now.is_none(),
        };
        if is_the_same {
            self.side.trial.of = now;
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
        let (Some(known), Some(lists)) = (self.known(thread, cx), self.lists(thread, cx)) else {
            return;
        };
        let trial = &self.side.trial;
        let before = trial.package.clone().zip(trial.it.clone());
        let before = before.filter(|_| trial.trouble.is_none());
        let going = go(link.clone(), of.folder.clone(), known, lists, before);
        let asked = link.run(going);
        self.ask_either(asked, window, cx, move |shell, went, window, cx| {
            let now = shell.side.trial.of.as_ref();
            let is_still_on = now.is_some_and(|now| now.is_the_same_try(&of));
            if shell.side.thread != Some(thread) || !is_still_on {
                return;
            }
            let Ok(went) = went else { return };
            let read = went.files.iter().chain(&went.watched).cloned().collect();
            let (drew, problem) = match went.drew {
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
                    name: it.is.tab().name.clone(),
                    icon: it.is.tab().icon.clone(),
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
            };
            shell.say_how_it_went(thread, tried, window, cx);
        });
    }

    fn is_trial_shown(&self) -> bool {
        let tried = self.side.trial.it.as_ref();
        tried.is_some_and(|it| self.side.tool().as_ref() == Some(&it.id))
    }

    fn asks_to_run(&self) -> bool {
        let trial = &self.side.trial;
        let has_agreed = trial.of.as_ref().is_some_and(|of| of.agreed.is_some());
        let brings_one = trial.it.as_ref().is_some_and(|it| it.program.is_some());
        brings_one && !has_agreed && trial.trouble.is_none()
    }

    fn let_it(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(it) = self.side.trial.it.clone() else {
            return;
        };
        let agree = {
            let it = it.clone();
            then(move |shell: &mut Self, _, cx| {
                let mark = it.mark.clone();
                if let Some(thread) = shell.side.thread {
                    shell.tell(LetTrialRun { thread, mark }, cx);
                }
            })
        };
        let title = format!("Let {} run its program?", it.is.shown_as().name);
        let (text, commands) = to_let_run(&it);
        self.confirm_with(title, text, commands, "Let it", agree, window, cx);
        self.shows_permissions(vec![Permissions::of(&*it)]);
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
        let said = link.ask(SayTried { thread, tried });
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
        let weight = match self.asks_to_run() {
            true => Weight::Plain,
            false => Weight::Main,
        };
        let keep = ui::button("keep-extension", "Keep it", weight, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.ask_to_keep(window, cx)));
        let asks_to_run = self.asks_to_run();
        let agree = asks_to_run.then(|| {
            ui::button("let-it", "Let it", Weight::Main, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.let_it(window, cx)))
        });
        let words = match asks_to_run {
            true => "Let it run its program?",
            false => "Only in this thread",
        };
        if trial.is_being_kept {
            let row = div()
                .px(px(16.))
                .pb(px(12.))
                .child(ui::busy("Keeping it", cx));
            return Some(row.into_any_element());
        }
        let row = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(ui::quiet(words, cx).flex_1().min_w_0())
            .child(stop)
            .children(agree)
            .children(is_fine.then_some(keep));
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
            self.tell(StopTrial { thread }, cx);
        }
    }

    fn ask_to_keep(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let trial = &self.side.trial;
        let (Some(it), Some(package)) = (trial.it.clone(), trial.package.clone()) else {
            return;
        };
        let name = it.is.shown_as().name.clone();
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
        let keep = then(move |shell: &mut Self, window, cx| {
            shell.keep_extension(&name, package.clone(), window, cx);
        });
        let asks = match self.extension(&it.id, cx) {
            Some(had) => Permissions::since(&*it, &*had),
            None => Permissions::of(&*it),
        };
        self.confirm_with(title, text, commands, button, keep, window, cx);
        self.shows_permissions(vec![asks]);
        self.marks_as_experimental(it.is_experimental);
    }

    fn keep_extension(
        &mut self,
        name: &str,
        package: Package,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(thread), Some(link)) = (self.side.thread, self.link(cx)) else {
            return;
        };
        self.side.trial.is_being_kept = true;
        cx.notify();
        let from = ExtensionFrom::Tried {
            package: package.clone(),
        };
        let what = format!("Couldn't keep {name}");
        let asked = link.ask(AddExtension { from });
        self.ask_either(asked, window, cx, move |shell, kept, _, cx| {
            shell.side.trial.is_being_kept = false;
            if let Err(why) = kept {
                return shell.failed(what, &why, cx);
            }
            shell.hub.update(cx, |hub, _| hub.packages.put(package));
            shell.tell(StopTrial { thread }, cx);
        });
    }
}
