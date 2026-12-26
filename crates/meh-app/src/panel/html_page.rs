use crate::{
    over::then,
    page::InWindow,
    shell::{At, Shell},
    ui::{self, sentence},
};
use gpui_kit::*;
use meh_client::{
    board::Board,
    html_page::{
        CONTINUE, GATEWAY_IS_AWAY, PAGE_IS_GONE, Page, PageAction, PageHost, PageKey, PageLocation,
        RequestRef,
    },
    query::Shows,
    views::Clicks,
};
use meh_link::api::views::{ClickInPanel, LookAtPanel, Looked, ReadThreadDetails, Saw};
use serde_json::Value;
use std::{cell::RefCell, sync::Arc};
use tokio::sync::oneshot;

enum Visible {
    Nothing,
    Loading,
    Page(Source),
}

struct Source {
    extension: String,
    location: PageLocation,
    title: String,
    at: Value,
    looked: Arc<Looked>,
}

fn is_gone(key: Option<&PageKey>, board: &Board) -> bool {
    key.is_some_and(|key| !key.is_available(board))
}

pub(super) fn why_not(now: &Shows<Looked>) -> Option<String> {
    match now {
        Shows::Not { why } => Some(why.clone()),
        Shows::Here { answer, .. } => match &answer.is {
            Saw::Failed(why) => Some(why.clone()),
            Saw::View(_) => None,
        },
        Shows::Before { .. } | Shows::NotYet { .. } => None,
    }
}

impl Shell {
    fn visible_page(&self, cx: &App) -> Visible {
        let title = || self.name_of_page(cx).unwrap_or_default();
        let its = match self.at {
            _ if self.is_covered(cx) => None,
            At::Thread(thread) if self.is_side_open() => {
                let looked = self.side.view.clone();
                let looked = looked.filter(|_| self.side_trouble(cx).is_none());
                let tab = self.side.tabs.current().map(|tab| tab.name.clone());
                looked
                    .zip(self.side.tool())
                    .map(|(looked, extension)| Source {
                        extension,
                        location: PageLocation::Thread(thread),
                        title: tab.unwrap_or_default(),
                        at: self.side.shown_at.clone(),
                        looked,
                    })
            }
            At::Extension(project, _) => match self.in_projects.shown() {
                Shows::Before { .. } => return Visible::Loading,
                now => now.here().cloned().and_then(|looked| {
                    let of = self.in_projects.asked()?;
                    Some(Source {
                        extension: of.extension.clone(),
                        location: PageLocation::Project(project),
                        title: title(),
                        at: of.at.clone().unwrap_or_default(),
                        looked,
                    })
                }),
            },
            At::PageOfAccount(id) => self.fields.its_view.shown().map(|(looked, at)| Source {
                extension: id.to_string(),
                location: PageLocation::Account,
                title: title(),
                at,
                looked,
            }),
            _ => None,
        };
        its.map_or(Visible::Nothing, Visible::Page)
    }

    pub fn sync_html_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let its = match self.visible_page(cx) {
            Visible::Page(its) if its.looked.page.is_some() => its,
            Visible::Loading if self.html.is_visible(cx) => return,
            _ => return self.html.unload(cx),
        };
        let Source {
            extension,
            location,
            title,
            at,
            looked,
        } = its;
        if self.html.is_the_same(&looked, location, &at) {
            let key = self.html.key(cx);
            if is_gone(key.as_ref(), &self.hub.read(cx).board) {
                return self.html.unload(cx);
            }
            return self.html.update_look(cx);
        }
        let board = &self.hub.read(cx).board;
        let gateway = board.link.as_ref().map(|link| link.paired().gateway);
        let page = gateway
            .zip(looked.page.as_deref())
            .and_then(|(gateway, page)| {
                Page::of(
                    (gateway, &extension, location),
                    (&looked.from, page),
                    &title,
                    Some(&at),
                )
            });
        match page.filter(|page| page.key.is_available(board)) {
            Some(page) => self.html.show(page, (looked, location, at), window, cx),
            None => self.html.unload(cx),
        }
    }

    pub(super) fn is_html_page(looked: Option<&Arc<Looked>>) -> bool {
        looked.is_some_and(|its| its.page.is_some())
    }

    pub(super) fn render_html_page(&self, cx: &App) -> AnyElement {
        match self.html.problem(cx) {
            Some(why) => ui::quiet(sentence(why), cx).px(px(16.)).into_any_element(),
            None => self.html.render(),
        }
    }

    pub(super) fn html_step_failed(
        &mut self,
        at: &Value,
        why: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        let at = Some(at).filter(|at| !at.is_null());
        let fail = |host: &mut PageHost<InWindow>| host.open_failed(at, why);
        let has_failed = self.html.with_host(cx, fail).unwrap_or_default();
        if has_failed {
            self.html.history = self.html.previous.take();
        }
        has_failed
    }

    pub(super) fn html_back(&self, up: Option<&Value>, cx: &App) -> Option<Option<Value>> {
        self.html.back(up, cx).map(|(to, _)| to)
    }

    pub(super) fn go_back_in_html(
        &mut self,
        up: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((Some(to), history)) = self.html.back(up, cx) {
            let clicked = self.view_now();
            self.look_at(to, &clicked, window, cx);
            self.html.history = history;
        }
    }

    pub fn handle_page_action(
        &mut self,
        action: &PageAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            PageAction::OpenStep { at, replace } => {
                let clicked = self.view_now();
                let from = self.html.at().cloned().unwrap_or_default();
                let history = self.html.history_after((&from, at), *replace, cx);
                let previous = self.html.history.take();
                if *replace && let At::PageOfAccount(_) = self.at {
                    return self.replaces_in_its_view(at.clone(), clicked.as_ref(), window, cx);
                }
                self.look_at(at.clone(), &clicked, window, cx);
                (self.html.history, self.html.previous) = (history, previous);
            }
            PageAction::Loaded => self.html.focus_once_loaded(cx),
            PageAction::OpenThread(thread) => self.go(At::Thread(*thread), window, cx),
            PageAction::OpenLink(url) => self.open_link(url, window, cx),
            PageAction::RunAction {
                request,
                action,
                confirm,
                user_activation,
            } => {
                let action = (action.clone(), *user_activation);
                self.run_page_action(*request, action, confirm.as_deref(), window, cx);
            }
            PageAction::ReadThreadDetails { request, read } => {
                self.read_page_details(*request, read.clone(), window, cx)
            }
            PageAction::KeyDown {
                key,
                ctrl,
                meta,
                alt,
                shift,
            } => {
                self.is_used_in_a_page(cx);
                let modifiers = Modifiers {
                    control: *ctrl,
                    alt: *alt,
                    shift: *shift,
                    platform: *meta,
                    function: false,
                };
                self.key_from_page(key, modifiers, window, cx);
            }
            PageAction::KeyUp(key) => self.a_key_was_released(&key.to_lowercase(), cx),
            PageAction::PointerDown => {
                self.is_used_in_a_page(cx);
                self.a_page_was_pressed(window, cx);
            }
        }
    }

    fn read_page_details(
        &self,
        request: RequestRef,
        read: ReadThreadDetails,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else {
            let why = Err(GATEWAY_IS_AWAY.to_owned());
            self.html.with_host(cx, |host| host.settle(request, why));
            return;
        };
        self.ask_either(link.ask(read), window, cx, move |shell, answer, _, cx| {
            shell
                .html
                .with_host(cx, |host| host.settle(request, answer));
        });
    }

    fn run_page_action(
        &mut self,
        request: RequestRef,
        (action, user_activation): (Value, bool),
        confirm: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(thread), Some(panel), Some(clicked)) =
            (self.side.thread, self.side.tool(), self.view_now())
        else {
            let gone = Err(PAGE_IS_GONE.to_owned());
            self.html.with_host(cx, |host| host.settle(request, gone));
            return;
        };
        let seen = LookAtPanel {
            thread,
            panel,
            at: clicked.at,
            page_hash: None,
        };
        let clicks = Clicks::in_panel(seen, clicked.from, action).activated(user_activation);
        let Some(question) = confirm else {
            return self.click_from_page(request, clicks, window, cx);
        };
        let (sure, is_sure) = oneshot::channel();
        let sure = RefCell::new(Some(sure));
        let run = then(move |_, _, _| {
            if let Some(sure) = sure.take() {
                let _ = sure.send(());
            }
        });
        self.confirm(question, "", CONTINUE, run, window, cx);
        cx.spawn_in(window, async move |shell, cx| {
            let is_sure = is_sure.await.is_ok();
            let _ = shell.update_in(cx, |shell, window, cx| match is_sure {
                true => shell.click_from_page(request, clicks, window, cx),
                false => drop(shell.html.with_host(cx, |host| host.cancel(request))),
            });
        })
        .detach();
    }

    fn click_from_page(
        &mut self,
        request: RequestRef,
        clicks: Clicks<ClickInPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let told = clicks.told();
        let (thread, panel) = (clicks.asked.thread, clicks.asked.panel.clone());
        self.does_then(clicks, window, cx, move |shell, ended, window, cx| {
            let finish =
                |host: &mut PageHost<InWindow>| host.finish_action(request, &told, ended.as_ref());
            let is_told = shell.html.with_host(cx, finish).unwrap_or_default();
            shell.looks_again_after(thread, &panel, ended.as_ref());
            match told.get().filter(|_| is_told) {
                Some(did) => shell.goes_to_what_started(thread, did, window, cx),
                None if is_told => {}
                None => return shell.shows_what_it_did(thread, ended, window, cx),
            }
            Ok(())
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::board::Stores;
    use meh_proto::id::DeviceId;
    use std::prelude::v1::test;

    #[test]
    fn a_page_that_could_not_be_made_is_not_taken_for_one_that_is_gone() {
        let board = Board::new(Stores::memory()).0;
        let removed = PageKey {
            gateway: DeviceId::made_at(1),
            extension: "graph".into(),
            from: "one".into(),
            location: PageLocation::Account,
            hash: String::new(),
        };
        assert!(is_gone(Some(&removed), &board));
        assert!(!is_gone(None, &board));
    }
}
