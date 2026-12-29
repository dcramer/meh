use crate::{
    html_page::Frame,
    overlays::then,
    page::InWindow,
    page_keys::KeySource,
    shell::{At, Shell},
    ui::{self, sentence},
};
use gpui_kit::*;
use meh_client::{
    client_state::ClientState,
    drafts::Of,
    html_page::{
        GATEWAY_IS_AWAY, PAGE_IS_COVERED, PAGE_IS_GONE, Page, PageAction, PageHost, PageKey,
        PageLocation, RequestRef,
    },
    query::{Fresh, Shows},
};
use meh_link::api::views::{Looked, ReadThreadDetails, Saw};
use meh_proto::{
    extension::{ExtensionId, PageId},
    id::ProjectId,
};
use serde_json::Value;
use std::{cell::RefCell, sync::Arc, time::Instant};

enum Visible {
    Nothing,
    Loading,
    Page(Box<Source>),
}

struct Source {
    extension: String,
    page: Option<PageId>,
    location: PageLocation,
    title: String,
    at: Value,
    looked: Arc<Looked>,
    is_fresh: bool,
}

fn is_gone(key: Option<&PageKey>, board: &ClientState) -> bool {
    key.is_some_and(|key| !key.is_available(board))
}

pub(super) fn why_not(now: &Shows<Looked>) -> Option<String> {
    match now {
        Shows::Not { why } => Some(why.clone()),
        Shows::Here { answer, is } if *is != Fresh::Coming => match &answer.is {
            Saw::Failed(why) => Some(why.clone()),
            Saw::View(_) => None,
        },
        Shows::Here { .. } | Shows::Before { .. } | Shows::NotYet { .. } => None,
    }
}

impl Shell {
    fn visible_page(&self, cx: &App) -> Visible {
        let title = || self.name_of_page(cx).unwrap_or_default();
        let its = match self.at {
            _ if self.is_covered(cx) => None,
            At::Extension(project, _, _) => match self.in_projects.shown() {
                Shows::Before { .. } => return Visible::Loading,
                now => {
                    let is_fresh = matches!(now.is(), Fresh::Now);
                    now.here().cloned().and_then(|looked| {
                        let of = self.in_projects.asked()?;
                        Some(Source {
                            extension: of.extension.clone(),
                            page: of.page,
                            location: PageLocation::Project(project),
                            title: title(),
                            at: of.at.clone().unwrap_or_default(),
                            looked,
                            is_fresh,
                        })
                    })
                }
            },
            At::PageOfAccount(id, page) => {
                let is_fresh = !self.fields.its_view.is_awaiting();
                self.fields.its_view.shown().map(|(looked, at)| Source {
                    extension: id.to_string(),
                    page,
                    location: PageLocation::Account,
                    title: title(),
                    at,
                    looked,
                    is_fresh,
                })
            }
            _ => None,
        };
        its.map_or(Visible::Nothing, |its| Visible::Page(Box::new(its)))
    }

    pub fn sync_html_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let its = match self.visible_page(cx) {
            Visible::Page(its) if its.looked.page.is_some() => *its,
            Visible::Loading if self.html.read(cx).is_visible(cx) => return,
            _ => {
                self.html.update(cx, |html, cx| html.unload(cx));
                return;
            }
        };
        let Source {
            extension,
            page,
            location,
            title,
            at,
            looked,
            is_fresh,
        } = its;
        if self.link(cx).is_none() || self.hub.read(cx).board.has_lost_its_gateway() {
            self.html_refresh_failed(GATEWAY_IS_AWAY, cx);
        }
        if self.html.read(cx).is_the_same(&looked, page, location, &at) {
            let key = self.html.read(cx).key(cx);
            if is_gone(key.as_ref(), &self.hub.read(cx).board) {
                self.html.update(cx, |html, cx| html.unload(cx));
                return;
            }
            self.html.update(cx, |html, cx| html.update_look(cx));
            return;
        }
        let board = &self.hub.read(cx).board;
        let gateway = board.link.as_ref().map(|link| link.paired().gateway);
        let built = gateway
            .zip(looked.page.as_deref())
            .and_then(|(gateway, html_page)| {
                Page::of(
                    (gateway, &extension, page, location),
                    (&looked.from, html_page),
                    &title,
                    Some(&at),
                )
            });
        match built.filter(|built| built.key.is_available(board)) {
            Some(built) => {
                self.html.update(cx, |html, cx| {
                    html.show(built, (looked, page, location, at), is_fresh, window, cx);
                });
            }
            None => self.html.update(cx, |html, cx| html.unload(cx)),
        }
    }

    pub(super) fn is_html_page(looked: Option<&Arc<Looked>>) -> bool {
        looked.is_some_and(|its| its.page.is_some())
    }

    pub(super) fn render_html_page(&self, cx: &App) -> AnyElement {
        let html = self.html.read(cx);
        match html.problem(cx) {
            Some(why) => ui::quiet(sentence(why), cx).px(px(16.)).into_any_element(),
            None => html.render(),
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
        let has_failed = self
            .html
            .update(cx, |html, cx| html.with_host(cx, fail))
            .unwrap_or_default();
        if has_failed {
            self.html
                .update(cx, |html, _| html.history = html.previous.take());
        }
        has_failed
    }

    pub(super) fn html_refresh_failed(&mut self, why: &str, cx: &mut Context<Self>) -> bool {
        let fail = |host: &mut PageHost<InWindow>| host.refresh_failed(why);
        self.html
            .update(cx, |html, cx| html.with_host(cx, fail))
            .unwrap_or_default()
    }

    pub(super) fn html_back(&self, up: Option<&Value>, cx: &App) -> Option<Option<Value>> {
        self.html.read(cx).back(up, cx).map(|(to, _)| to)
    }

    pub(super) fn go_back_in_html(
        &mut self,
        up: Option<&Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((Some(to), history)) = self.html.read(cx).back(up, cx) {
            let clicked = self.view_now();
            self.look_at(to, &clicked, window, cx);
            self.html.update(cx, |html, _| html.history = history);
        }
    }

    pub fn handle_page_action(
        &mut self,
        frame: WeakEntity<Frame>,
        action: &PageAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(request) = action.refused_when_covered()
            && self.refuses_when_covered(&frame, request, cx)
        {
            return;
        }
        let accept = |request: &RequestRef, cx: &mut Context<Self>| {
            let _ = frame.update(cx, |frame, _| frame.accept(*request));
        };
        match action {
            PageAction::OpenStep { at, replace } => {
                let clicked = self.view_now();
                let from = self.html.read(cx).at().cloned().unwrap_or_default();
                let history = self.html.read(cx).history_after((&from, at), *replace, cx);
                let previous = self.html.update(cx, |html, _| html.history.take());
                let moved = if *replace && let At::PageOfAccount(..) = self.at {
                    self.replaces_in_its_view(at.clone(), clicked.as_ref(), window, cx)
                } else {
                    self.look_at(at.clone(), &clicked, window, cx)
                };
                if moved {
                    self.html.update(cx, |html, _| {
                        (html.history, html.previous) = (history, previous)
                    });
                } else {
                    self.html.update(cx, |html, _| html.history = previous);
                }
            }
            PageAction::Loaded => self.html.update(cx, |html, cx| html.focus_once_loaded(cx)),
            PageAction::OpenThread(request, thread) => {
                accept(request, cx);
                self.go(At::Thread(*thread), window, cx);
            }
            PageAction::OpenLink(request, url) => {
                accept(request, cx);
                self.open_link(url, window, cx);
            }
            PageAction::Copy(request, text) => {
                accept(request, cx);
                #[expect(clippy::disallowed_methods, reason = "the page shows it was copied")]
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            }
            PageAction::Refresh => self.refresh_html_page(cx),
            PageAction::OpenPrompt {
                request,
                text,
                project,
                source,
            } => {
                accept(request, cx);
                self.open_prompt_from_page(text.clone(), *project, source.clone(), window, cx);
            }
            PageAction::RunAction { request, .. } => {
                let gone = Err(PAGE_IS_GONE.to_owned());
                let _ = frame.update(cx, |frame, _| frame.settle(*request, gone));
            }
            PageAction::ReadThreadDetails { request, read } => {
                self.read_page_details_for(frame, *request, read.clone(), window, cx)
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
                self.key_from_page(KeySource::ExtensionPage, key, modifiers, window, cx);
            }
            PageAction::KeyUp(key) => self.talk_key_was_released(&key.to_lowercase(), cx),
            PageAction::PointerDown => self.is_used_in_a_page(cx),
            PageAction::CoverPressed => {
                self.is_used_in_a_page(cx);
                self.a_page_was_pressed(window, cx);
            }
        }
    }

    pub fn refuses_when_covered(
        &self,
        frame: &WeakEntity<Frame>,
        request: RequestRef,
        cx: &mut Context<Self>,
    ) -> bool {
        let is_covered = self.covers_pages(KeySource::ExtensionPage, cx);
        if is_covered {
            let refused = Err(PAGE_IS_COVERED.to_owned());
            let _ = frame.update(cx, |frame, _| frame.settle(request, refused));
        }
        is_covered
    }

    fn refresh_html_page(&mut self, cx: &mut Context<Self>) {
        if self.link(cx).is_none() || self.hub.read(cx).board.has_lost_its_gateway() {
            self.html_refresh_failed(GATEWAY_IS_AWAY, cx);
            return;
        }
        match self.at {
            At::Extension(..) => {
                if !self.in_projects.asks_again() {
                    self.html_refresh_failed(PAGE_IS_GONE, cx);
                }
            }
            At::PageOfAccount(..) => self.draw_its_view(true, cx),
            _ => {
                self.html_refresh_failed(PAGE_IS_GONE, cx);
            }
        }
    }

    pub(crate) fn open_prompt_from_page(
        &mut self,
        text: String,
        project: Option<ProjectId>,
        source: Option<(ExtensionId, String)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (resolved, prompt_source) = {
            let hub = self.hub.read(cx);
            let state = &hub.index.state;
            let prompt_source = source.and_then(|(ext, src)| state.prompt_source(ext, src));
            let resolved = project
                .filter(|project| state.projects.contains_key(project))
                .or_else(|| match self.at {
                    At::Thread(thread) => {
                        hub.index.threads.get(&thread).map(|listed| listed.project)
                    }
                    _ => None,
                })
                .or_else(|| {
                    prompt_source
                        .as_ref()
                        .and_then(|ps| state.prompt_project(ps.extension, &ps.source))
                });
            (resolved, prompt_source)
        };
        let has_draft = {
            let hub = self.hub.read(cx);
            let drafts = hub.drafts();
            !drafts.text(&Of::New).trim().is_empty()
                || !drafts.attached(&Of::New).is_empty()
                || hub.is_arriving(&Of::New)
        };
        if !has_draft {
            return self.open_prompt(text, resolved, prompt_source, window, cx);
        }
        self.prompt_enter_guard.arm(Instant::now());
        let payload = RefCell::new(Some((text, resolved, prompt_source)));
        let run = then(move |shell, window, cx| {
            if let Some((text, resolved, prompt_source)) = payload.take() {
                shell.open_prompt(text, resolved, prompt_source, window, cx);
            }
        });
        self.confirm(
            "Replace your draft in New thread?",
            "",
            "Replace",
            run,
            window,
            cx,
        );
        self.has_to_be_read_first();
    }

    pub(crate) fn read_page_details_for(
        &self,
        frame: WeakEntity<Frame>,
        request: RequestRef,
        read: ReadThreadDetails,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else {
            let why = Err(GATEWAY_IS_AWAY.to_owned());
            let _ = frame.update(cx, |frame, _| frame.settle(request, why));
            return;
        };
        self.ask_either(link.ask(read), window, cx, move |_, answer, _, cx| {
            let _ = frame.update(cx, |frame, _| frame.settle(request, answer));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::client_state::Stores;
    use meh_proto::id::DeviceId;
    use std::prelude::v1::test;

    #[test]
    fn a_page_that_could_not_be_made_is_not_taken_for_one_that_is_gone() {
        let board = ClientState::new(Stores::memory()).0;
        let removed = PageKey {
            gateway: DeviceId::made_at(1),
            extension: "graph".into(),
            page: None,
            from: "one".into(),
            location: PageLocation::Account,
            hash: String::new(),
        };
        assert!(is_gone(Some(&removed), &board));
        assert!(!is_gone(None, &board));
    }
}
