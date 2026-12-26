use super::{Side, TERMINAL, html_page::why_not};
use crate::{hub::Status, launching::shown_once_drawn, shell::Shell, ui::sentence};
use gpui_kit::*;
use meh_client::{
    link::needs_a_newer_mehd,
    opening::Opening,
    query::Shows,
    views::{CHANGE, needs_a_newer_gateway, what_opens},
};
use meh_link::api::views::{GetPanels, LookAtPanel, Looked, Panels, Saw};
use meh_proto::{
    pr::PULL_REQUEST_PANEL,
    ui::{Around, Tab as Plugin, View},
};
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(Debug, PartialEq, Eq)]
enum Came {
    Nothing,
    View,
    Trouble,
}

pub(super) fn seen(looked: &Looked) -> Option<&View> {
    match &looked.is {
        Saw::View(view) => Some(view),
        Saw::Failed(_) => None,
    }
}

pub(super) fn place_in(panel: &str, looking: &Value) -> Option<Value> {
    match looking.is_null() {
        true => (panel == PULL_REQUEST_PANEL).then(|| json!({ "all": true })),
        false => Some(looking.clone()),
    }
}

impl Side {
    pub(super) fn plugin(&self, id: &str) -> Option<&Plugin> {
        self.there.tabs.iter().find(|plugin| plugin.id == id)
    }

    pub(super) fn tool(&self) -> Option<String> {
        match &self.tabs.at {
            Some(key) => key.tool().map(str::to_owned),
            None => {
                let below = self.there.tabs.iter().find(|plugin| plugin.below);
                below.map(|plugin| plugin.id.clone())
            }
        }
    }

    pub(super) fn view(&self) -> Option<&View> {
        self.view.as_deref().and_then(seen)
    }

    pub(super) fn up(&self) -> Value {
        self.around.up.clone().unwrap_or_default()
    }

    pub(super) fn show(&mut self, looked: Arc<Looked>) {
        if self.shown_at != self.looking {
            let left = std::mem::replace(&mut self.shown_at, self.looking.clone());
            self.places.keep(left, self.scroll.offset());
            self.scroll = ScrollHandle::new();
            let before = self.places.of(&self.shown_at);
            if let Some(before) = before.filter(|_| !self.is_typing()) {
                self.scroll.set_offset(before);
            }
            self.line = super::Line::default();
            self.reset_unfolded();
        }
        if let Saw::View(view) = &looked.is {
            self.line.show_in(view);
        }
        self.around = looked.around.clone();
        self.view = Some(looked);
    }

    pub(super) fn panels(&self) -> Shows<Panels> {
        let mut all = self.panels.all();
        let its = all.next();
        its.map_or(Shows::NotYet { is_slow: false }, |its| {
            its.without_drawing()
        })
    }

    fn begins_another_trial(&mut self, tries: Option<u64>) -> bool {
        std::mem::replace(&mut self.tries, tries) != tries && tries.is_some()
    }

    pub(super) fn is_slow(&self) -> bool {
        let now = self.look.as_ref().map(|its| its.without_drawing());
        matches!(now, Some(Shows::NotYet { is_slow: true }))
    }

    pub(super) fn why_old(&self) -> Option<String> {
        self.view.as_ref()?;
        let now = self.look.as_ref()?.without_drawing();
        now.here().and_then(|_| now.why_not())
    }

    fn takes(&mut self, now: Shows<Looked>) -> Came {
        let (view, trouble) = match now {
            Shows::Before { .. } => return Came::Nothing,
            Shows::Here { answer, .. } => match &answer.is {
                Saw::View(_) => (Some(answer), None),
                Saw::Failed(why) => (None, Some(sentence(why))),
            },
            Shows::NotYet { .. } => (None, None),
            Shows::Not { why } => (None, Some(sentence(&why))),
        };
        let is_shown = match (&view, &self.view) {
            (Some(view), Some(shown)) => Arc::ptr_eq(view, shown),
            (view, shown) => view.is_none() && shown.is_none(),
        };
        if is_shown && trouble == self.trouble {
            return Came::Nothing;
        }
        self.trouble = trouble;
        match (view, &self.trouble) {
            (Some(view), _) => {
                self.show(view);
                Came::View
            }
            (None, trouble) => {
                self.view = None;
                self.around = Around {
                    search: self.around.search.take(),
                    ..Around::default()
                };
                match trouble {
                    Some(_) => Came::Trouble,
                    None => Came::Nothing,
                }
            }
        }
    }
}

impl Shell {
    pub(super) fn why_no_views(&self, cx: &App) -> Option<String> {
        let hub = self.hub.read(cx);
        match hub.status {
            _ if !needs_a_newer_gateway(&hub.index) => None,
            _ if hub.board.cant_ask_for_views() => Some(needs_a_newer_mehd(&hub.gateway_name())),
            Status::Offline(_) => Some(hub.board.nothing_new()),
            _ => None,
        }
    }

    pub(super) fn has_heard_of_panels(&self, cx: &App) -> bool {
        self.why_no_views(cx).is_some()
            || match self.side.panels() {
                Shows::NotYet { is_slow } => is_slow,
                Shows::Here { .. } | Shows::Before { .. } | Shows::Not { .. } => true,
            }
    }

    fn panels_asked_for(&self, cx: &App) -> Option<GetPanels> {
        let index = &self.hub.read(cx).index;
        let has_started = self.has_started(cx) && !needs_a_newer_gateway(index);
        let thread = self.side.thread.filter(|_| has_started)?;
        let only = match self.is_side_open() || self.trying(cx).is_some() {
            true => None,
            false => Some(what_opens(index, CHANGE)?.to_owned()),
        };
        Some(GetPanels { thread, only })
    }

    pub(super) fn follow_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = self.panels_asked_for(cx);
        self.side.panels.are(&self.hub.read(cx).board, asked);
        let tries = self.trying(cx).map(|its| its.since);
        if self.side.begins_another_trial(tries) {
            self.side.panels.asks_again();
        }
        let now = self.side.panels();
        if let Some(there) = now.here()
            && !Arc::ptr_eq(there, &self.side.there)
        {
            self.side.there = there.clone();
            cx.notify();
        }
        self.side.has_seen_what_it_did(&now.is());
        self.follow_trial(cx);
        self.shut_whats_gone(window, cx);
    }

    fn looks_at(&self, cx: &App) -> Option<LookAtPanel> {
        let panel = self.side.tool().filter(|panel| panel != TERMINAL)?;
        let is_there = self.is_side_open() && self.has_started(cx);
        let can = is_there && !needs_a_newer_gateway(&self.hub.read(cx).index);
        Some(LookAtPanel {
            thread: self.side.thread.filter(|_| can)?,
            at: place_in(&panel, &self.side.looking),
            panel,
            page_hash: None,
        })
    }

    pub(super) fn follow_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.looks_at(cx);
        let is_new = next.as_ref() != self.side.look.as_ref().map(|look| look.of());
        match (&mut self.side.look, next) {
            _ if !is_new => {}
            (look, None) => *look = None,
            (Some(look), Some(next)) if look.of().panel == next.panel => look.turns_to(next),
            (look, Some(next)) => *look = Some(self.hub.read(cx).board.shows(next)),
        }
        if let Some(look) = self.side.look.as_ref().filter(|_| is_new) {
            let is_first = self.side.view.is_none();
            let mut opening = Opening::of_panel(&look.of().panel, is_first);
            if look.without_drawing().here().is_some() {
                opening.was_here(true);
            }
            self.side.opening = Some(opening);
        }
        self.follow_view(window, cx);
        self.follow_unfolded(cx);
    }

    pub(super) fn side_trouble(&self, cx: &App) -> Option<String> {
        let needs = self.what_the_gateway_needs(cx);
        needs.or_else(|| self.side.trouble.clone())
    }

    fn what_the_gateway_needs(&self, cx: &App) -> Option<String> {
        let is_here = match &self.side.tabs.at {
            Some(key) => key.tool().is_some_and(|id| id != TERMINAL),
            None => true,
        };
        let is_here = is_here && self.is_side_open() && self.has_started(cx);
        let why = self.why_no_views(cx).filter(|_| is_here);
        why.map(|why| sentence(&why))
    }

    fn follow_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(now) = self.side.look.as_ref().map(|look| look.without_drawing()) else {
            return;
        };
        if let Some(why) = why_not(&now)
            && self.side.looking != self.side.shown_at
            && self.html_step_failed(&self.side.looking.clone(), &sentence(&why), cx)
        {
            self.side.looking = self.side.shown_at.clone();
            return self.follow_look(window, cx);
        }
        match self.side.takes(now) {
            Came::Nothing => return,
            Came::View => {
                if let Some(opening) = self.side.opening.take() {
                    shown_once_drawn(opening, window, cx);
                }
            }
            Came::Trouble => {
                if let Some(opening) = self.side.opening.take() {
                    opening.failed(self.hub.read(cx).fails_as());
                }
            }
        }
        cx.notify();
        if let Some(View::Page { url: Some(url) }) = self.side.view()
            && let Some(at) = self.side.tabs.at.clone()
        {
            let url = url.clone();
            self.open_page(&url, window, cx);
            return self.shut_tab(&at, window, cx);
        }
        self.search_came(window, cx);
        self.follow_files(window, cx);
        self.follow_unfolded(cx);
        self.tell_whats_open(window, cx);
    }

    pub(super) fn show_tool(&mut self, at: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.side.stops_typing();
        self.html.history = None;
        self.side.looking = at;
        self.follow_look(window, cx);
        cx.notify();
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use meh_client::query::Fresh;
    use serde_json::json;
    use std::prelude::v1::test;

    fn text(says: &str) -> View {
        let text = says.to_owned();
        View::Text { text }
    }

    fn looked(is: Saw) -> Arc<Looked> {
        Arc::new(Looked {
            is,
            around: Around {
                up: Some(json!({"file": "src"})),
                ..Around::default()
            },
            from: "a".to_owned(),
            as_of: "1".to_owned(),
            page: None,
        })
    }

    pub fn drawn_as(view: View) -> Arc<Looked> {
        looked(Saw::View(Box::new(view)))
    }

    fn drawn(says: &str) -> Arc<Looked> {
        looked(Saw::View(Box::new(text(says))))
    }

    fn here(answer: Arc<Looked>) -> Shows<Looked> {
        let is = Fresh::Now;
        Shows::Here { answer, is }
    }

    #[test]
    fn a_view_stays_while_the_next_one_comes_and_goes_with_whoever_answered() {
        let mut side = Side::default();
        assert_eq!(side.takes(here(drawn("one"))), Came::View);
        side.looking = json!({"file": "src/main.rs"});
        let answer = drawn("one");
        let is_slow = true;
        let before = Shows::Before { answer, is_slow };
        assert_eq!(side.takes(before), Came::Nothing);
        assert_eq!(side.view(), Some(&text("one")));
        assert_eq!(side.takes(here(drawn("two"))), Came::View);
        assert_eq!(side.view(), Some(&text("two")));
        assert_eq!(side.takes(Shows::NotYet { is_slow }), Came::Nothing);
        assert_eq!(side.view(), None, "it was from the account before");
    }

    #[test]
    fn whats_drawn_again_keeps_where_you_scrolled_and_another_place_doesnt() {
        let mut side = Side::default();
        let scrolls = |side: &Side| side.scroll.set_offset(point(px(0.), px(-90.)));
        let is_scrolled = |side: &Side| side.scroll.offset().y != px(0.);
        side.takes(here(drawn("one")));
        scrolls(&side);
        side.takes(here(drawn("one, again")));
        assert!(is_scrolled(&side));
        side.looking = json!({"file": "src"});
        side.takes(here(drawn("two")));
        assert!(!is_scrolled(&side));
        side.looking = Value::Null;
        side.takes(here(drawn("one")));
        assert!(is_scrolled(&side), "you come back to where you were");
    }

    #[test]
    fn the_tabs_are_asked_for_again_once_for_each_trial() {
        let mut side = Side::default();
        for (tries, begins) in [
            (None, false),
            (Some(1), true),
            (Some(1), false),
            (Some(2), true),
            (None, false),
            (Some(2), true),
        ] {
            assert_eq!(side.begins_another_trial(tries), begins, "{tries:?}");
        }
    }

    #[test]
    fn what_failed_says_why_and_leads_back_to_the_start() {
        let mut side = Side::default();
        side.takes(here(drawn("one")));
        assert_eq!(side.up(), json!({"file": "src"}));
        let failed = looked(Saw::Failed("it broke".to_owned()));
        assert_eq!(side.takes(here(failed.clone())), Came::Trouble);
        assert_eq!(side.trouble.as_deref(), Some("It broke."));
        assert_eq!((side.view(), side.up()), (None, Value::Null));
        assert_eq!(side.takes(here(failed)), Came::Nothing, "it said so");
        let why = "can't reach atlas".to_owned();
        assert_eq!(side.takes(Shows::Not { why }), Came::Trouble);
        assert_eq!(side.takes(here(drawn("one"))), Came::View);
        assert_eq!(side.trouble, None);
    }

    #[test]
    fn an_answer_thats_only_older_is_still_shown() {
        let mut side = Side::default();
        let answer = drawn("one");
        for is in [
            Fresh::Coming,
            Fresh::AsOf("As of 2 hours ago".to_owned()),
            Fresh::Failed("it broke".to_owned()),
        ] {
            let answer = answer.clone();
            side.takes(Shows::Here { answer, is });
            assert_eq!(side.view(), Some(&text("one")));
            assert_eq!(side.trouble, None);
        }
    }
}
