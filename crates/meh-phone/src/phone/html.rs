use super::{Actor, Done};
use crate::{drafts, paired, panel::html_page::Confirmed};
use meh_client::{
    compose,
    drafts::Of,
    formatting::sentence,
    html_page::{GATEWAY_IS_AWAY, PAGE_IS_GONE, PageAction, PageLocation, RequestRef},
    id_across_versions,
    views::Clicks,
};
use meh_link::{api::views::ClickInPanel, shared::PromptSource};
use meh_proto::{
    extension::ExtensionId,
    id::{ProjectId, ThreadId},
    thread::ThreadTarget,
};
use serde_json::{Value, json};

impl Actor {
    pub(super) fn sync_html(&mut self) {
        if let Some((at, why)) = self.panel.failed_html_step(&self.board) {
            self.html.open_failed(at.as_ref(), &sentence(&why));
        }
        if self.board.link.is_none() || self.board.has_lost_its_gateway() {
            self.html.refresh_failed(GATEWAY_IS_AWAY);
        } else if let Some(why) = self.panel.failed_html_refresh() {
            self.html.refresh_failed(&sentence(&why));
        }
        let visible = self.panel.visible_page(&self.board);
        let closed = self.html.sync(visible, &self.board, &self.look);
        self.panel.html_problem = self.html.problem();
        self.tell_each(closed);
    }

    pub(super) fn handle_html_message(&mut self, message: &Value, attaching_new: bool) {
        let action = self.html.handle_message(message);
        self.dirty |= self.html.problem().is_some();
        match action {
            None | Some(PageAction::Loaded) => {}
            Some(PageAction::OpenStep { at, replace }) => {
                self.panel.open_html_step(&self.board, at, replace);
                self.dirty = true;
            }
            Some(PageAction::OpenThread(request, thread)) => {
                self.html.accept(request);
                self.open_thread_from_html(thread);
            }
            Some(PageAction::OpenLink(request, url)) => match meh_client::read_link(&url) {
                Some(thread) => {
                    self.html.accept(request);
                    self.open_thread_from_html(thread);
                }
                None if meh_client::webview_inbound::opens_outside(&url) => {
                    self.html.accept(request);
                    self.open_link(&url);
                }
                None => {
                    self.html.settle(
                        request,
                        Err("That address only opens on a computer".to_owned()),
                    );
                }
            },
            Some(PageAction::Copy(request, text)) => {
                self.html.accept(request);
                self.tell(json!({"heard": "copy", "text": text}));
            }
            Some(PageAction::Refresh) => {
                if self.board.link.is_none() || self.board.has_lost_its_gateway() {
                    self.html.refresh_failed(GATEWAY_IS_AWAY);
                } else if self.panel.refresh_html() {
                    self.dirty = true;
                } else {
                    self.html.refresh_failed(PAGE_IS_GONE);
                }
            }
            Some(PageAction::OpenPrompt {
                request,
                text,
                project,
                source,
            }) => {
                self.html.accept(request);
                self.open_prompt_from_html(text, project, source, attaching_new);
            }
            Some(PageAction::RunAction {
                request,
                action,
                confirm,
                user_activation,
            }) => {
                let clicks = self.panel.html_action(action);
                let clicks = clicks.map(|its| its.activated(user_activation));
                match (clicks, confirm) {
                    (None, _) => {
                        self.html.settle(request, Err(PAGE_IS_GONE.to_owned()));
                    }
                    (Some(clicks), Some(question)) => {
                        let confirm = self.html.confirm(request, &question, clicks);
                        self.tell(confirm);
                    }
                    (Some(clicks), None) => self.run_html_action(request, clicks),
                }
            }
            Some(PageAction::ReadThreadDetails { request, read }) => {
                let Some(link) = &self.board.link else {
                    self.html.settle(request, Err(GATEWAY_IS_AWAY.to_owned()));
                    return;
                };
                let (details, done) = (link.ask(read), self.done.clone());
                self.runtime.spawn(async move {
                    let details = details.await.map_err(|error| paired::words(&error));
                    let _ = done.send(Done::HtmlDetailsRead(request, details));
                });
            }
            Some(
                PageAction::KeyDown { .. }
                | PageAction::KeyUp(_)
                | PageAction::PointerDown
                | PageAction::CoverPressed,
            ) => {
                self.you.uses();
            }
        }
    }

    pub(super) fn open_thread_from_html(&self, thread: ThreadId) {
        self.tell(json!({"heard": "open_thread_from_html", "thread": thread}));
    }

    pub(super) fn open_prompt_from_view(
        &mut self,
        text: String,
        source: Option<String>,
        attaching_new: bool,
    ) {
        if meh_proto::ui::html_page::validate_prompt(&text, source.as_deref()).is_some() {
            return;
        }
        let text = meh_proto::ui::html_page::sanitize_prompt(&text);
        if text.trim().is_empty() {
            return;
        }
        let (project, thread, source) = self.panel.prompt_context(source);
        self.open_prompt_with_thread(text, project, thread, source, attaching_new, false);
    }

    fn open_prompt_from_html(
        &mut self,
        text: String,
        project: Option<ProjectId>,
        source: Option<(ExtensionId, String)>,
        attaching_new: bool,
    ) {
        let thread = self.html.key().and_then(|key| match key.location {
            PageLocation::Thread(thread) => Some(thread),
            _ => None,
        });
        self.open_prompt_with_thread(text, project, thread, source, attaching_new, true);
    }

    fn open_prompt_with_thread(
        &mut self,
        text: String,
        project: Option<ProjectId>,
        thread: Option<ThreadId>,
        source: Option<(ExtensionId, String)>,
        attaching_new: bool,
        from_html: bool,
    ) {
        let state = &self.board.index.state;
        let prompt_source = source.and_then(|(ext, src)| state.prompt_source(ext, src));
        let index = &self.board.index;
        let resolved = compose::prompt_target(index, project, thread, prompt_source.as_ref());
        let has_text = !self.board.drafts().text(&Of::New).trim().is_empty();
        let has_files = !self.board.drafts().attached(&Of::New).is_empty();
        let has_in_flight = attaching_new || self.arriving.contains_key(&Of::New);
        if has_text || has_files || has_in_flight {
            let confirm = self.html.confirm_prompt(
                "Replace your draft in New thread?",
                text,
                resolved,
                prompt_source,
                from_html,
            );
            self.tell(confirm);
            return;
        }
        self.apply_prompt_from_html(text, resolved, prompt_source);
    }

    fn apply_prompt_from_html(
        &mut self,
        text: String,
        target: Option<ThreadTarget>,
        source: Option<PromptSource>,
    ) {
        *self.draft_generations.entry(Of::New).or_default() += 1;
        self.board.replace_prompt(&text, source, target.is_none());
        self.tell_each(drafts::replaced(&self.board, &Of::New, &text));
        match target {
            Some(target) => self.starting.go_to(&self.board.index, target),
            None => self.starting.choose_project(),
        }
        self.flush();
        self.tell(json!({
            "heard": "open_prompt_from_html",
            "project": target.and_then(id_across_versions),
            "needs_project": target.is_none(),
        }));
    }

    fn run_html_action(&mut self, request: RequestRef, clicks: Clicks<ClickInPanel>) {
        let (thread, told) = (clicks.asked.thread, clicks.told());
        self.does_then(clicks, move |ended| {
            Done::HtmlActionEnded(request, thread, told, ended)
        });
        self.tell_panel();
    }

    pub(super) fn answer_html_confirmation(&mut self, number: u64, yes: bool) {
        if let Some(confirmed) = self.html.answer_confirmation(number, yes) {
            match confirmed {
                Confirmed::Action { request, clicks } => {
                    self.run_html_action(request, *clicks);
                }
                Confirmed::Prompt {
                    text,
                    target,
                    source,
                } => self.apply_prompt_from_html(text, target, source),
            }
        }
    }
}
