use super::{
    Key,
    extensions::{to_agree_to, to_let_run},
    permissions::{Permissions, Wants},
};
use crate::{
    look::look,
    over::then,
    shell::Shell,
    ui::{self, Weight, mono, sentence},
};
use gpui_kit::*;
use meh_client::{acts::InWords as _, query::Fresh, tabs::Tab};
use meh_link::api::{
    threads::{LetTrialRun, StopTrial},
    views::{BeingTried, KeepTried},
};
use meh_proto::{
    extension::{is_experimental, ours_in},
    thread::Trying,
};

fn asks_to_run(tried: &BeingTried, trying: &Trying) -> bool {
    let runs = tried.is.as_ref().is_some_and(|its| its.runs_a_program());
    runs && trying.agreed.is_none() && tried.problem.is_none()
}

impl Shell {
    pub(super) fn trying<'a>(&self, cx: &'a App) -> Option<&'a Trying> {
        let threads = &self.hub.read(cx).index.threads;
        let listed = threads.get(&self.side.thread?)?;
        listed.summary.trying.as_ref()
    }

    pub(super) fn tried(&self, cx: &App) -> Option<&BeingTried> {
        let tried = self.side.there.tried.as_ref()?;
        self.trying(cx).map(|_| tried)
    }

    fn trial_on_screen(&self, cx: &App) -> Option<&BeingTried> {
        let is_shown = |its: &&BeingTried| self.side.tool().as_ref() == Some(&its.extension);
        self.tried(cx).filter(is_shown)
    }

    pub(super) fn follow_trial(&mut self, cx: &mut Context<Self>) {
        let is_new = self.side.panels().is() == Fresh::Now && !self.side.there.is_away;
        let its = self.trying(cx).zip(self.tried(cx));
        let Some((trying, tried)) = its.filter(|_| is_new) else {
            return;
        };
        let since = trying.since;
        let ours = tried
            .is
            .as_ref()
            .and_then(|its| ours_in(&its.manifest).ok());
        if let Some(ours) = ours {
            let shown = ours.tab();
            let key = Key::Tool(tried.extension.clone());
            let tab = Tab::new(key, &shown.name, &shown.icon);
            self.side.tabs.tries(tab, since);
            self.keep_tabs(cx);
        }
    }

    pub(super) fn has_trial_trouble(&self, cx: &App) -> bool {
        let tried = self.trial_on_screen(cx);
        tried.is_some_and(|its| its.problem.is_some())
    }

    fn asks_to_run(&self, tried: &BeingTried, cx: &App) -> bool {
        self.trying(cx)
            .is_some_and(|trying| asks_to_run(tried, trying))
    }

    fn let_it(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let its = self.tried(cx).and_then(|its| Some((its.is.clone()?, its)));
        let Some((is, tried)) = its else { return };
        let Some(wants) = Wants::of_kept(&tried.extension, &is) else {
            return;
        };
        let agree = {
            let mark = is.mark.clone();
            then(move |shell: &mut Self, _, cx| {
                let mark = mark.clone();
                if let Some(thread) = shell.side.thread {
                    shell.tell(LetTrialRun { thread, mark }, cx);
                }
            })
        };
        let title = format!("Let {} run its program?", is.name().unwrap_or_default());
        let (text, commands) = to_let_run(&is);
        self.confirm_with(title, text, commands, "Let it", agree, window, cx);
        let state = &self.hub.read(cx).index.state;
        self.shows_permissions(vec![Permissions::of(state, wants)]);
    }

    pub(super) fn render_trial(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tried = self.trial_on_screen(cx)?;
        let trouble = tried.problem.as_deref().map(|why| {
            mono(sentence(why))
                .text_size(px(12.))
                .text_color(look(cx).failed)
                .min_w_0()
        });
        let is_fine = trouble.is_none();
        let stop = ui::button("stop-trying", "Stop", Weight::Quiet, cx)
            .on_click(cx.listener(|shell, _, _, cx| shell.stop_trying(cx)));
        let asks_to_run = self.asks_to_run(tried, cx);
        let weight = match asks_to_run {
            true => Weight::Plain,
            false => Weight::Main,
        };
        let keep = ui::button("keep-extension", "Keep it", weight, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.ask_to_keep(window, cx)));
        let agree = asks_to_run.then(|| {
            ui::button("let-it", "Let it", Weight::Main, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.let_it(window, cx)))
        });
        let words = match asks_to_run {
            true => "Let it run its program?",
            false => "Only in this thread",
        };
        let thread = self.side.thread;
        let keeps = |keeps: &KeepTried| Some(keeps.thread) == thread;
        if self.is_doing(keeps, cx) {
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
        let its = self.tried(cx).and_then(|its| Some((its.is.clone()?, its)));
        let Some((is, tried)) = its else { return };
        let name = is.name().unwrap_or_default();
        let id = tried.extension.as_str();
        let state = &self.hub.read(cx).index.state;
        let had = state.extensions.get(id);
        let (title, button) = match had {
            Some(_) => (format!("Replace {name}?"), "Replace it"),
            None => (format!("Keep {name}?"), "Keep it"),
        };
        let Some(wants) = Wants::of_kept(id, &is) else {
            return;
        };
        let asks = match had.and_then(|had| Wants::of_kept(id, had)) {
            Some(had) => Permissions::since(state, wants, had),
            None => Permissions::of(state, wants),
        };
        let (text, commands) = to_agree_to(&is);
        let is_marked = is_experimental(&is.manifest);
        let keep = then(move |shell: &mut Self, _, cx| {
            if let Some(thread) = shell.side.thread {
                let mark = is.mark.clone();
                let keeps = KeepTried { thread, mark };
                shell.does(keeps.said_as(format!("keep {name}")), cx);
            }
        });
        self.confirm_with(title, text, commands, button, keep, window, cx);
        self.shows_permissions(vec![asks]);
        self.marks_as_experimental(is_marked);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_proto::extension::{Kept, Package};
    use serde_json::json;
    use std::prelude::v1::test;

    #[test]
    fn it_asks_once_and_only_for_a_program_that_would_run() {
        let manifest = json!({"name": "toy", "extensions": {"tools.meh": {
            "api": 11, "panel": {"name": "Toy", "icon": "box"},
        }}});
        let mut package = Package::new(manifest.to_string(), "");
        let tried = |package: &Package, problem: Option<&str>| BeingTried {
            extension: "own:toy".to_owned(),
            is: Some(Kept::without_files(package)),
            program: None,
            problem: problem.map(str::to_owned),
        };
        let trying = |agreed: Option<&str>| Trying {
            folder: "toy".to_owned(),
            since: 1,
            agreed: agreed.map(str::to_owned),
        };
        assert!(!asks_to_run(&tried(&package, None), &trying(None)));
        let servers = json!({"mcpServers": {"toy": {"command": "node", "args": ["a.mjs"]}}});
        let servers = servers.to_string().into();
        package.files.insert("mcp.json".to_owned(), servers);
        assert!(asks_to_run(&tried(&package, None), &trying(None)));
        assert!(!asks_to_run(&tried(&package, None), &trying(Some("1"))));
        let broken = tried(&package, Some("it broke"));
        assert!(!asks_to_run(&broken, &trying(None)));
    }
}
