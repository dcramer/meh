use crate::{
    over::then,
    page::InWindow,
    shell::{At, Shell},
    ui::{self, sentence},
};
use gpui_kit::*;
use meh_client::{
    in_html::{CONTINUE, Call, Html, On, Page, Wants},
    query::Shows,
    views::Clicks,
};
use meh_link::api::views::{ClickInPanel, LookAtPanel, LookAtThread, Looked, Saw};
use serde_json::Value;
use std::{cell::RefCell, sync::Arc};
use tokio::sync::oneshot;

enum Here {
    Nothing,
    StillComing,
    Its(Its),
}

struct Its {
    extension: String,
    on: On,
    title: String,
    at: Value,
    looked: Arc<Looked>,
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
    fn html_here(&self, cx: &App) -> Here {
        let title = || self.name_of_page(cx).unwrap_or_default();
        let its = match self.at {
            _ if self.is_covered() => None,
            At::Thread(thread) if self.is_side_open() => {
                let looked = self.side.view.clone();
                let looked = looked.filter(|_| self.side_trouble(cx).is_none());
                let tab = self.side.tabs.current().map(|tab| tab.name.clone());
                looked.zip(self.side.tool()).map(|(looked, extension)| Its {
                    extension,
                    on: On::Thread(thread),
                    title: tab.unwrap_or_default(),
                    at: self.side.shown_at.clone(),
                    looked,
                })
            }
            At::Extension(project, _) => match self.in_projects.shown() {
                Shows::Before { .. } => return Here::StillComing,
                now => now.here().cloned().and_then(|looked| {
                    let of = self.in_projects.asked()?;
                    Some(Its {
                        extension: of.extension.clone(),
                        on: On::Project(project),
                        title: title(),
                        at: of.at.clone().unwrap_or_default(),
                        looked,
                    })
                }),
            },
            At::PageOfAccount(id) => self.fields.its_view.shown().map(|(looked, at)| Its {
                extension: id.to_string(),
                on: On::Account,
                title: title(),
                at,
                looked,
            }),
            _ => None,
        };
        its.map_or(Here::Nothing, Here::Its)
    }

    pub fn html_follows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let its = match self.html_here(cx) {
            Here::Its(its) if its.looked.page.is_some() => its,
            Here::StillComing if self.html.is_shown(cx) => return,
            _ => return self.html.leaves(cx),
        };
        let Its {
            extension,
            on,
            title,
            at,
            looked,
        } = its;
        if self.html.is_the_same(&looked, on, &at) {
            let key = self.html.key(cx);
            if !key.is_some_and(|key| key.is_there(&self.hub.read(cx).board)) {
                return self.html.leaves(cx);
            }
            return self.html.looks(cx);
        }
        let board = &self.hub.read(cx).board;
        let gateway = board.link.as_ref().map(|link| link.paired().gateway);
        let page = gateway
            .zip(looked.page.as_deref())
            .and_then(|(gateway, page)| {
                Page::of(
                    (gateway, &extension, on),
                    (&looked.from, page),
                    &title,
                    Some(&at),
                )
            });
        match page.filter(|page| page.key.is_there(board)) {
            Some(page) => self.html.shows(page, (looked, on, at), window, cx),
            None => self.html.leaves(cx),
        }
    }

    pub(super) fn is_in_html(looked: Option<&Arc<Looked>>) -> bool {
        looked.is_some_and(|its| its.page.is_some())
    }

    pub(super) fn render_html(&self, cx: &App) -> AnyElement {
        match self.html.why_not() {
            Some(why) => ui::quiet(sentence(why), cx).px(px(16.)).into_any_element(),
            None => self.html.render(),
        }
    }

    pub(super) fn html_stays(&self, at: &Value, why: &str, cx: &mut Context<Self>) -> bool {
        let at = Some(at).filter(|at| !at.is_null());
        self.html
            .with(cx, |html| html.couldnt_open(at, why))
            .unwrap_or_default()
    }

    pub fn html_wants(&mut self, wants: &Wants, window: &mut Window, cx: &mut Context<Self>) {
        match wants {
            Wants::Open { at, replace } => {
                let clicked = self.view_now();
                if *replace && let At::PageOfAccount(_) = self.at {
                    return self.replaces_in_its_view(at.clone(), clicked.as_ref(), window, cx);
                }
                self.look_at(at.clone(), &clicked, window, cx);
            }
            Wants::Thread(thread) => self.go(At::Thread(*thread), window, cx),
            Wants::Link(url) => self.open_link(url, window, cx),
            Wants::Act {
                call,
                action,
                confirm,
                ..
            } => self.html_acts(*call, action.clone(), confirm.as_deref(), window, cx),
            Wants::Details { call, asks } => self.html_details(*call, asks.clone(), window, cx),
            Wants::Key {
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
            Wants::Released(key) => self.a_key_was_released(&key.to_lowercase(), cx),
            Wants::Pressed => {
                self.is_used_in_a_page(cx);
                self.a_page_was_pressed(window, cx);
            }
        }
    }

    fn html_details(
        &self,
        call: Call,
        asks: LookAtThread,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else {
            let why = Err("The gateway is away".to_owned());
            self.html.with(cx, |html| html.answers(call, why));
            return;
        };
        self.ask_either(link.ask(asks), window, cx, move |shell, answer, _, cx| {
            shell.html.with(cx, |html| html.answers(call, answer));
        });
    }

    fn html_acts(
        &mut self,
        call: Call,
        action: Value,
        confirm: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(thread), Some(panel), Some(clicked)) =
            (self.side.thread, self.side.tool(), self.view_now())
        else {
            return;
        };
        let seen = LookAtPanel {
            thread,
            panel,
            at: clicked.at,
            has: None,
        };
        let clicks = Clicks::in_panel(seen, clicked.from, action);
        let Some(question) = confirm else {
            return self.html_clicks(call, clicks, window, cx);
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
                true => shell.html_clicks(call, clicks, window, cx),
                false => drop(shell.html.with(cx, |html| html.wasnt_confirmed(call))),
            });
        })
        .detach();
    }

    fn html_clicks(
        &mut self,
        call: Call,
        clicks: Clicks<ClickInPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let told = clicks.told();
        let (thread, panel) = (clicks.asked.thread, clicks.asked.panel.clone());
        self.does_then(clicks, window, cx, move |shell, ended, window, cx| {
            let its = |html: &mut Html<InWindow>| html.did(call, &told, ended.as_ref());
            let is_told = shell.html.with(cx, its).unwrap_or_default();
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
