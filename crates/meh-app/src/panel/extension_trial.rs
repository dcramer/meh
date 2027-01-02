use super::Key;
use crate::{
    shell::Shell,
    theme::look,
    ui::{self, Weight, mono, sentence},
};
use gpui_kit::*;
use meh_client::{query::Fresh, tabs::Tab};
use meh_link::api::{
    extensions::view_model::Button,
    threads::StopTrial,
    views::{BeingTried, KeepTried},
};
use meh_proto::thread::Trying;

fn still_asks_to_run<'a>(tried: &'a BeingTried, trying: &Trying) -> Option<&'a Button> {
    let lets_run = tried.lets_run.as_ref();
    lets_run.filter(|_| trying.agreed.is_none())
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

    fn trial_for(&self, key: Option<&Key>, cx: &App) -> Option<&BeingTried> {
        let is_shown = |its: &&BeingTried| key.and_then(Key::tool) == Some(its.extension.as_str());
        self.tried(cx).filter(is_shown)
    }

    pub(super) fn follow_trial(&mut self, cx: &mut Context<Self>) {
        let is_new = self.side.panels().is() == Fresh::Now && !self.side.there.is_away;
        let its = self.trying(cx).zip(self.tried(cx));
        let Some((trying, tried)) = its.filter(|_| is_new) else {
            return;
        };
        let since = trying.since;
        if let Some(its) = &tried.tab {
            let key = Key::Tool(tried.extension.clone());
            let tab = Tab::new(key, &its.name, &its.icon);
            self.side.tabs.tries(tab, since);
            self.keep_tabs(cx);
        }
    }

    pub(super) fn has_trial_trouble(&self, key: &Key, cx: &App) -> bool {
        let tried = self.trial_for(Some(key), cx);
        tried.is_some_and(|its| its.problem.is_some())
    }

    pub(super) fn render_trial(
        &self,
        key: Option<&Key>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tried = self.trial_for(key, cx)?;
        let trouble = tried.problem.as_deref().map(|why| {
            mono(sentence(why))
                .text_size(ui::text::NOTE)
                .text_color(look(cx).failed)
                .min_w_0()
        });
        let stop = ui::button("stop-trying", "Stop", Weight::Quiet, cx)
            .on_click(cx.listener(|shell, _, _, cx| shell.stop_trying(cx)));
        let trying = self.trying(cx)?;
        let lets_run = still_asks_to_run(tried, trying);
        let (words, weight) = match lets_run {
            Some(_) => ("Allow this extension to run its program?", Weight::Plain),
            None => ("Only in this thread", Weight::Main),
        };
        let buttons = [(lets_run, Weight::Main), (tried.keep.as_ref(), weight)];
        let buttons = buttons
            .into_iter()
            .filter_map(|(it, weight)| self.drawn_button(it?, &tried.extension, weight, cx));
        let buttons: Vec<_> = buttons.collect();
        let thread = self.side.thread;
        let keeps = |keeps: &KeepTried| Some(keeps.thread) == thread;
        if self.is_doing(keeps, cx) {
            let row = div()
                .px(px(16.))
                .pb(px(12.))
                .child(ui::busy("Keeping extension", cx));
            return Some(row.into_any_element());
        }
        let row = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(ui::quiet(words, cx).flex_1().min_w_0())
            .child(stop)
            .children(buttons);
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::prelude::v1::test;

    #[test]
    fn it_asks_once_to_run_a_program() {
        let does = json!({"type": "unknown"});
        let button = json!({"label": "Allow", "name": "Allow", "does": does});
        let tried = json!({"extension": "own:toy", "lets_run": button});
        let tried: BeingTried = serde_json::from_value(tried).unwrap();
        let asks = |agreed: Option<&str>| {
            let trying = Trying {
                folder: "toy".to_owned(),
                since: 1,
                agreed: agreed.map(str::to_owned),
            };
            still_asks_to_run(&tried, &trying).is_some()
        };
        assert!(asks(None));
        assert!(!asks(Some("1")));
    }
}
