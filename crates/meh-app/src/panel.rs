mod actions;
mod charts;
pub(crate) mod code;
#[cfg(all(test, target_os = "linux"))]
mod component_tests;
mod extension_pages;
mod extension_trial;
mod header;
pub(crate) mod host;
mod html_page;
pub(crate) mod layout;
pub(crate) mod line_scroll;
pub(crate) mod overview;
mod project_pages;
pub(crate) mod prompts;
pub(crate) mod reply_menu;
mod routing;
mod select;
mod split_bar;
pub(crate) mod subthreads;
mod tabs;
pub(crate) mod view;

use self::subthreads::AllSubthreads;
pub(crate) use self::{charts::meter, layout::AROUND};
pub use self::{
    extension_pages::{AccountPageNav, ItsView},
    host::InputsInView,
    project_pages::InProjects,
};
use crate::{
    app_state::Status,
    cards::{self, CardCtx, CardEvent, OpenCardArgs, RenderCardCtx},
    overlays::{Line as MenuLine, Sits, then},
    page::Page,
    page_keys::KeySource,
    pane_resize::ResizeEdge,
    shell::{At, GAP, Shell, TabFocus},
    theme::look,
    titlebar,
    ui::{self, sentence},
    ui_inspector::InPage,
};
use gpui_kit::{component::text::TextViewState, prelude::FluentBuilder as _, *};
use meh_app_web::web::Web;
use meh_client::{
    cards::{CardId, MOST_LOADED, MOST_OPEN},
    link::needs_a_newer_mehd,
    outbox::is_starting,
    query::{LiveQueries, LiveQuery, Shows},
    tabs::{Key, Tabs, is_same_key},
    thread_artifacts::ThreadArtifacts,
    views::{CHANGE, needs_a_newer_gateway, what_opens},
};
use meh_link::api::{
    ICON_OF_SCREENS, OnScreen,
    spaces::{GetSpaceBrief, GetSpaceFiles, GetSpaceMemory},
    threads::ThingPage,
    usage::GetThreadUsage,
    views::{GetPanels, LookAtPanel, Looked, Panels, Saw},
};
use meh_proto::{
    id::{ArtifactId, DeviceId, ThreadId},
    pr::{PULL_REQUEST_PANEL, PrId},
    ui::{TERMINAL_PANEL as TERMINAL, Tab as Plugin, View},
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    rc::Rc,
    sync::Arc,
};

const MOST_OVERVIEWS: usize = 20;

pub type Region = Rc<Cell<Option<Bounds<Pixels>>>>;

#[derive(Default)]
struct OverviewState {
    overview_scroll: ScrollHandle,
    details_scroll: ScrollHandle,
    prints: BTreeSet<String>,
}

pub(crate) struct MarkdownPreview {
    pub hash: String,
    pub text: String,
    pub truncated: bool,
    pub view: Entity<TextViewState>,
    pub _watching: Subscription,
}

#[derive(Default)]
pub struct Side {
    pub(crate) thread: Option<ThreadId>,
    panels: LiveQueries<GetPanels>,
    there: Arc<Panels>,
    pub(crate) tabs: Tabs,
    things: Arc<ThingPage>,
    newest: LiveQueries<ThreadArtifacts>,
    used: LiveQueries<GetThreadUsage>,
    pub(crate) space_brief: LiveQueries<GetSpaceBrief>,
    pub(crate) space_memory: LiveQueries<GetSpaceMemory>,
    pub(crate) space_files: LiveQueries<GetSpaceFiles>,
    pub(crate) space_brief_preview: Option<MarkdownPreview>,
    pub(crate) space_memory_preview: Option<MarkdownPreview>,
    info_look: Option<LiveQuery<LookAtPanel>>,
    info_view: Option<Arc<Looked>>,
    pub(crate) subthreads: AllSubthreads,
    pub(crate) clicked: Option<(String, bool)>,
    is_there: Option<bool>,
    lost_gateway: bool,
    prints: BTreeSet<String>,
    details_scroll: ScrollHandle,
    doing: Option<actions::Doing>,
    pub(crate) on_screen: Vec<OnScreen>,
    following: Option<Task<()>>,
    file_meta: BTreeMap<String, (String, u64)>,
    tries: Option<u64>,
    pub(crate) covers_main: bool,
    pub(crate) is_brief: bool,
    pub(crate) temp_right_open: bool,
    pub(crate) narrow_pane_open: bool,
    pub(crate) show_archived_artifacts: bool,
    pub(crate) last_kept_tabs: Option<Tabs>,
    known_thread_artifacts: Option<(ThreadId, u64, u64, BTreeSet<ArtifactId>)>,
    overview_scroll: ScrollHandle,
    overviews: VecDeque<(ThreadId, OverviewState)>,
}

impl Side {
    pub fn has_a_thread(&self) -> bool {
        self.thread.is_some()
    }

    pub(super) fn plugin(&self, id: &str) -> Option<&Plugin> {
        self.there.tabs.iter().find(|plugin| plugin.id == id)
    }

    fn below_tool(&self) -> Option<String> {
        self.there
            .tabs
            .iter()
            .find(|plugin| plugin.below)
            .map(|plugin| plugin.id.clone())
    }

    pub(super) fn info_view(&self) -> Option<&View> {
        self.info_view.as_deref().and_then(cards::panel::seen_view)
    }

    pub(super) fn panels(&self) -> Shows<Panels> {
        let mut all = self.panels.all();
        all.next().map_or(Shows::NotYet { is_slow: false }, |its| {
            its.without_drawing()
        })
    }

    fn begins_another_trial(&mut self, tries: Option<u64>) -> bool {
        std::mem::replace(&mut self.tries, tries) != tries && tries.is_some()
    }

    fn switch_thread(&mut self, thread: Option<ThreadId>, tabs: Tabs) {
        if let Some(before) = self.thread {
            let state = OverviewState {
                overview_scroll: std::mem::take(&mut self.overview_scroll),
                details_scroll: std::mem::take(&mut self.details_scroll),
                prints: std::mem::take(&mut self.prints),
            };
            self.overviews.retain(|(of, _)| *of != before);
            self.overviews.push_front((before, state));
            self.overviews.truncate(MOST_OVERVIEWS);
        }
        let restored = thread
            .and_then(|thread| {
                let pos = self.overviews.iter().position(|(of, _)| *of == thread)?;
                self.overviews.remove(pos).map(|(_, state)| state)
            })
            .unwrap_or_default();
        self.thread = thread;
        self.tabs = tabs;
        self.last_kept_tabs = None;
        self.panels = LiveQueries::default();
        self.there = Arc::default();
        self.things = Arc::default();
        self.newest = LiveQueries::default();
        self.used = LiveQueries::default();
        self.space_brief = LiveQueries::default();
        self.space_memory = LiveQueries::default();
        self.space_files = LiveQueries::default();
        self.space_brief_preview = None;
        self.space_memory_preview = None;
        self.info_look = None;
        self.info_view = None;
        self.subthreads = AllSubthreads::default();
        self.clicked = None;
        self.is_there = None;
        self.doing = None;
        self.on_screen.clear();
        self.following = None;
        self.tries = None;
        self.covers_main = false;
        self.is_brief = false;
        self.temp_right_open = false;
        self.narrow_pane_open = false;
        self.show_archived_artifacts = false;
        self.overview_scroll = restored.overview_scroll;
        self.details_scroll = restored.details_scroll;
        self.prints = restored.prints;
    }

    pub(crate) fn forget_thread(&mut self, thread: ThreadId) {
        self.overviews.retain(|(of, _)| *of != thread);
    }

    pub(crate) fn clear_all(&mut self) {
        self.overviews.clear();
        self.file_meta.clear();
        self.lost_gateway = false;
        self.switch_thread(None, Tabs::default());
    }
}

impl Shell {
    pub fn card_webs(&self, cx: &App) -> Vec<(Rc<Web>, Region)> {
        let mut webs: Vec<_> = self
            .cards
            .iter()
            .filter_map(|(_, card)| {
                let surface = card.surface(cx)?;
                Some((surface.web, surface.bounds))
            })
            .collect();
        if let Some((_, card)) = &self.standalone_artifact
            && let Some(surface) = crate::cards::OpenCard::surface(card, cx)
        {
            webs.push((surface.web, surface.bounds));
        }
        webs
    }

    pub fn card_names(&self, cx: &App) -> Vec<(InPage, Region, Option<String>)> {
        let mut names: Vec<_> = self
            .cards
            .iter()
            .filter_map(|(_, card)| {
                let surface = card.surface(cx)?;
                let (names, label) = surface.names?;
                Some((names, surface.bounds, label))
            })
            .collect();
        if let At::Artifact(active_id) = self.at
            && !self.shows_trouble
            && let Some((id, card)) = &self.standalone_artifact
            && *id == active_id
            && let Some(surface) = crate::cards::OpenCard::surface(card, cx)
            && let Some((page_names, label)) = surface.names
        {
            names.push((page_names, surface.bounds, label));
        }
        names
    }

    pub fn card_blocks(&self, cx: &App) -> Vec<Entity<Page>> {
        self.cards
            .iter()
            .filter_map(|(_, card)| card.block_page(cx))
            .collect()
    }

    pub fn card_threads(&self, cx: &App) -> Vec<ThreadId> {
        let mut threads = vec![];
        for id in [self.main_card_id(), self.split_card_id()]
            .into_iter()
            .flatten()
        {
            if let Some(card) = self.cards.get(&id) {
                threads.extend(card.shows_threads(cx));
            }
        }
        if let Some(view) = self.side.info_view() {
            threads.extend(view.threads());
        }
        threads
    }

    pub fn cover_pages(&mut self, cx: &mut Context<Self>) {
        let is_covered = self.covers_pages(KeySource::ExtensionPage, cx);
        self.html
            .update(cx, |html, cx| html.set_covered(is_covered, cx));
        for (_, card) in self.cards.iter_mut() {
            card.set_covered(is_covered, cx);
        }
        if let Some((_, card)) = &mut self.standalone_artifact {
            crate::cards::OpenCard::set_covered(card, is_covered, cx);
        }
    }

    pub fn let_go_of_cards(&self, cx: &App) {
        for (web, _) in self.card_webs(cx) {
            web.let_go();
        }
    }

    pub(crate) fn split_card_id(&self) -> Option<CardId> {
        let thread = self.side.thread?;
        let key = self.side.tabs.split_active_key()?.clone();
        Some(CardId::new(thread, key))
    }

    pub(crate) fn main_card_id(&self) -> Option<CardId> {
        let thread = self.side.thread?;
        let key = self.side.tabs.main_current()?.key.clone();
        Some(CardId::new(thread, key))
    }

    pub(crate) fn narrow_split_key(&self) -> Option<&Key> {
        self.side
            .narrow_pane_open
            .then(|| self.side.tabs.split_active_key())
            .flatten()
    }

    pub(crate) fn is_narrow_overview(&self) -> bool {
        self.side.narrow_pane_open && self.side.tabs.split_active_key().is_none()
    }

    pub(crate) fn active_card_id(&self, window: &Window) -> Option<CardId> {
        let thread = self.side.thread?;
        if self.is_on_main_tab() {
            return self.main_card_id();
        }
        if self.is_narrow_workspace(window) {
            return self
                .narrow_split_key()
                .map(|key| CardId::new(thread, key.clone()));
        }
        if self.is_right_pane_visible(window) {
            return self.split_card_id();
        }
        None
    }

    fn is_in_the_active_tab(&self, panel: &str) -> bool {
        let active = self
            .side
            .tabs
            .main_current()
            .map(|tab| &tab.key)
            .or_else(|| self.side.tabs.split_active_key());
        active.is_some_and(|key| key.tool() == Some(panel))
    }

    pub fn is_on_main_tab(&self) -> bool {
        matches!(self.at, At::Thread(_)) && self.side.tabs.main_current().is_some()
    }

    pub fn has_active_tab(&self) -> bool {
        self.is_on_main_tab()
    }

    pub fn is_right_pane_open(&self) -> bool {
        matches!(self.at, At::Thread(_)) && (self.kept.panel_open || self.side.temp_right_open)
    }

    pub fn is_right_pane_visible(&self, window: &Window) -> bool {
        self.is_right_pane_open() && !self.is_on_main_tab() && !self.is_narrow_workspace(window)
    }

    pub fn is_narrow_showing_panel(&self, window: &Window) -> bool {
        matches!(self.at, At::Thread(_))
            && !self.is_on_main_tab()
            && self.is_narrow_workspace(window)
            && self.side.narrow_pane_open
    }

    fn window_can_show_cards(&self, window: &Window, cx: &App) -> bool {
        window.is_visible()
            && !self.is_minimized
            && self.hub.read(cx).shut_out().is_none()
            && !self.is_covered(cx)
            && !self.shows_trouble
    }

    fn visible_card_ids(&self, window: &Window, cx: &App) -> Vec<CardId> {
        if !self.window_can_show_cards(window, cx) {
            return vec![];
        }
        self.active_card_id(window).into_iter().collect()
    }

    pub fn sync_visible_cards(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visible = self.visible_card_ids(window, cx);
        for id in &visible {
            self.ensure_card(id, None, true, window, cx);
        }
        let mut ctx = CardCtx { window, cx };
        self.cards.sync_visible(&visible, &mut ctx);
        self.cards.trim(MOST_LOADED, MOST_OPEN, &ctx);
        self.sync_standalone_artifact(window, cx);
    }

    pub fn pause_all_cards(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut ctx = CardCtx { window, cx };
        self.cards.sync_visible(&[], &mut ctx);
        if let Some((_, card)) = &mut self.standalone_artifact {
            crate::cards::OpenCard::hidden(card, window, cx);
        }
    }

    pub(crate) fn ensure_card(
        &mut self,
        id: &CardId,
        initial_at: Option<Value>,
        quiet: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let in_tab = self.side.tabs.has_main(&id.key) || self.is_narrow_workspace(window);
        if let Some(card) = self.cards.get_mut(id) {
            card.set_in_tab(in_tab, cx);
            if let Some(at) = initial_at {
                card.open_at(at, window, cx);
            }
            return true;
        }
        if let Some(existing) = self.cards.find_same(id) {
            self.cards.rekey(&existing, id.clone());
            if let Some(card) = self.cards.get_mut(id) {
                card.set_in_tab(in_tab, cx);
                if let Some(at) = initial_at {
                    card.open_at(at, window, cx);
                }
            }
            return true;
        }
        let saved = self.cards.take_saved(id);
        let file_meta = match &id.key {
            Key::File(path) | Key::Picture(path) => self.side.file_meta.get(path).cloned(),
            _ => None,
        };
        let tab = self
            .side
            .tabs
            .open
            .iter()
            .chain(self.side.tabs.split.iter())
            .chain(self.side.tabs.main.iter())
            .find(|tab| is_same_key(&tab.key, &id.key))
            .cloned();
        let args = OpenCardArgs {
            hub: self.hub.clone(),
            main_page: self.page.clone(),
            holes: self.holes.clone(),
            spots: self.spots.clone(),
            tab: tab.as_ref(),
            file_meta,
            on_screen: &self.side.on_screen,
            total_things: self.side.things.total,
            saved,
            initial_at,
            quiet,
            in_tab,
        };
        let Some(card) = cards::open(id, args, window, cx) else {
            return false;
        };
        let has_block_page = card.block_page(cx).is_some();
        self.cards.insert(id.clone(), card);
        if has_block_page {
            self.tell_pages_whats_around(cx);
        }
        true
    }

    pub(crate) fn handle_card_event(
        &mut self,
        event: &CardEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            CardEvent::OpenTab { tab, in_tab } => {
                self.open_tab_where(tab.clone(), *in_tab, window, cx)
            }
            CardEvent::OpenPage(url) => self.open_page(url, window, cx),
            CardEvent::OpenFile(path) => {
                if let Some(thread) = self.side.thread {
                    self.open_file(thread, path.clone(), false, window, cx);
                }
            }
            CardEvent::OpenFileIn { thread, path } => {
                if self.side.thread != Some(*thread) || !matches!(self.at, At::Thread(_)) {
                    self.go(At::Thread(*thread), window, cx);
                }
                self.open_file(*thread, path.clone(), false, window, cx);
            }
            CardEvent::OpenArtifact(artifact) => {
                if matches!(self.at, At::Artifact(_)) || self.side.thread.is_none() {
                    self.open_artifact_from_place(*artifact, window, cx);
                } else if let Some(summary) =
                    self.hub.read(cx).index.artifacts.get(artifact).cloned()
                {
                    self.open_tab_where(
                        meh_client::tabs::Tab::artifact(&summary),
                        false,
                        window,
                        cx,
                    );
                }
            }
            CardEvent::OpenChanges(path) => self.open_changes(path, false, window, cx),
            CardEvent::DeleteSpace(space) => self.delete_space(*space, window, cx),
            CardEvent::CloseAutomation(id) => {
                let key = Key::Automation(*id);
                self.close_split_tab(&key, window, cx);
                self.close_main_tab(&key, window, cx);
            }
            CardEvent::OpenThread(thread) => self.go(At::Thread(*thread), window, cx),
            CardEvent::OpenLink(url) => self.open_link(url, window, cx),
            CardEvent::OpenExtensionSettings(id) => {
                self.go(At::ExtensionSettings(*id), window, cx);
            }
            CardEvent::OpenPrompt {
                text,
                project,
                source,
            } => {
                self.open_prompt_from_page(text.clone(), *project, source.clone(), window, cx);
            }
            CardEvent::PageNavigated { from, to } => self.go_to_page_from(from, to, window, cx),
            CardEvent::AttachPicture(picture) => {
                self.attach_picture(picture, window, cx);
            }
            CardEvent::SayFromScreen {
                thread,
                things,
                text,
                screen,
            } => {
                if self.says_from_a_screen(*thread, things, text, window, cx) {
                    screen.update(cx, |screen, cx| screen.was_sent(window, cx));
                    if self.is_side_alone(window) {
                        self.done_unseen("Sent", cx);
                    }
                }
            }
            CardEvent::PinArtifact { artifact, pinned } => {
                self.pin_artifact(*artifact, *pinned, window, cx);
            }
            CardEvent::ArtifactArchived { artifact, name } => {
                self.notify_artifact_archived(*artifact, name.clone(), cx);
            }
            CardEvent::DeleteArtifact { artifact, name } => {
                self.confirm_delete_artifact(*artifact, name.clone(), window, cx);
            }
            CardEvent::ExportArtifactHtml {
                summary,
                files,
                state,
            } => {
                self.open_export_artifact_dialog(
                    summary.clone(),
                    files.clone(),
                    state.clone(),
                    window,
                    cx,
                );
            }
            CardEvent::OpenArtifactPrompt {
                thread,
                origin,
                text,
                title,
            } => {
                self.open_artifact_prompt_dialog(
                    *thread,
                    origin.clone(),
                    text.clone(),
                    title.clone(),
                    window,
                    cx,
                );
            }
            CardEvent::ConfirmArtifactRestore(req) => {
                self.open_artifact_restore_dialog(req, window, cx);
            }
            CardEvent::SayBelow(say) => {
                self.say_below(say, window, cx);
            }
            CardEvent::DraftNote { thread, text } => {
                let of = meh_client::drafts::Of::note(*thread);
                self.hub.update(cx, |hub, cx| hub.types(&of, text, cx));
            }
            CardEvent::SaveFile(linked) => self.save_file(linked.clone(), window, cx),
            CardEvent::SaveBlock { at, page } => {
                let asked = page.read(cx).saves_block(*at);
                self.gets_block(asked, window, cx, Self::save_block);
            }
            CardEvent::Copy(text) => {
                #[expect(clippy::disallowed_methods, reason = "the page shows it was copied")]
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            }
            CardEvent::Done(message) => self.done_unseen(message.clone(), cx),
            CardEvent::ReplyTo { thread, reply_to } => {
                self.set_explicit_reply(*thread, reply_to.clone(), None, window, cx);
            }
            CardEvent::Toast { title, body } => self.failed(title.clone(), body, cx),
            CardEvent::Cant(message) => self.cant(message.clone(), cx),
            CardEvent::ShowMenu { title, at, lines } => {
                let menu_lines = menu_lines_from(lines);
                self.show_menu_of(title, *at, menu_lines, window, cx);
            }
            CardEvent::Confirm {
                question,
                button,
                reply,
            } => {
                if let Some(reply) = reply.take() {
                    confirm_card(self, question.clone(), button.clone(), reply, window, cx);
                }
            }
            CardEvent::FocusMain => self.focus_main(window, cx),
            #[cfg(target_os = "linux")]
            CardEvent::ReleasePage => self.let_go_of_page(cx),
            #[cfg(target_os = "linux")]
            CardEvent::WebShortcut(action) => {
                self.run_shortcut(KeySource::Preview, action.boxed_clone(), window, cx);
            }
            CardEvent::PageWants {
                page,
                thread,
                wants,
            } => self.page_wants(page, *thread, wants, window, cx),
            CardEvent::KeyFromPage {
                panel,
                key,
                modifiers,
            } => {
                let source = match self.is_in_the_active_tab(panel) {
                    true => KeySource::ExtensionTab,
                    false => KeySource::ExtensionPage,
                };
                self.key_from_page(source, key, *modifiers, window, cx);
            }
            CardEvent::FromPage {
                frame,
                request,
                event,
            } => {
                if self.refuses_when_covered(frame, *request, cx) {
                    return;
                }
                if !matches!(
                    **event,
                    CardEvent::Confirm { .. } | CardEvent::RunPanelAction(_)
                ) {
                    let _ = frame.update(cx, |frame, _| frame.accept(*request));
                }
                self.handle_card_event(event, window, cx);
            }
            CardEvent::KeyUpInPage(key) => self.talk_key_was_released(key, cx),
            CardEvent::CoverPressed => self.a_page_was_pressed(window, cx),
            CardEvent::PagePressed => {
                if !self.is_on_main_tab() {
                    self.pin_active_preview(cx);
                }
                self.is_used_in_a_page(cx);
                self.page_took_focus(window, cx);
            }
            CardEvent::PageUsed => {
                if !self.is_on_main_tab() {
                    self.pin_active_preview(cx);
                }
                self.is_used_in_a_page(cx);
            }
            CardEvent::RunPanelAction(action) => {
                if !self.is_on_main_tab() {
                    self.pin_active_preview(cx);
                }
                self.run_panel_action(
                    action.thread,
                    action.panel.clone(),
                    action.at.clone(),
                    action.from.clone(),
                    action.action.clone(),
                    action.said.clone(),
                    action.html_reply.clone(),
                    window,
                    cx,
                );
            }
            CardEvent::OpenArtifactExtension {
                artifact,
                extension,
            } => {
                if !self.is_on_main_tab() {
                    self.pin_active_preview(cx);
                }
                self.open_artifact_extension(*artifact, extension.clone(), window, cx);
            }
            CardEvent::ReadThreadDetails {
                frame,
                request,
                read,
            } => self.read_page_details_for(frame.clone(), *request, read.clone(), window, cx),
        }
    }

    pub fn side_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.side_opened_at(TabFocus::Restore, window, cx);
    }

    pub(crate) fn side_opened_at(
        &mut self,
        focus: TabFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let thread = self.at.thread();
        if self.side.thread == thread {
            if thread.is_some() {
                match focus {
                    TabFocus::Restore => {}
                    TabFocus::Conversation => self.select_tab(None, window, cx),
                    TabFocus::Tab(key) => self.select_tab(Some(key), window, cx),
                }
            }
            return;
        }
        let stored = thread.and_then(|thread| self.hub.read(cx).prefs.tabs.get(&thread).cloned());
        let mut tabs = stored.clone().unwrap_or_default().restored();
        let restored_pr = thread.and_then(|thread| {
            let hub = self.hub.read(cx);
            let listed = hub.index.threads.get(&thread);
            let name = match listed.map(|it| it.summary.pull_requests().count()) {
                Some(n) if n > 1 => "Pull requests",
                _ => "Pull request",
            };
            tabs.restore_pull_request(name, |id| {
                listed.is_some_and(|listed| {
                    listed
                        .summary
                        .pull_requests()
                        .any(|pr| PrId::of_url(&pr.url).as_ref() == Some(id))
                })
            })
        });
        tabs.absorb_legacy_side();
        let preserved_pending_subthread = matches!(focus, TabFocus::Restore)
            && tabs.active_subthread.is_some_and(|sub| {
                let hub = self.hub.read(cx);
                hub.status != Status::Online && !hub.index.threads.contains_key(&sub)
            });
        tabs.active_subthread = None;
        let quiet = matches!(focus, TabFocus::Restore);
        match focus {
            TabFocus::Restore => {}
            TabFocus::Conversation => {
                tabs.main_at = None;
            }
            TabFocus::Tab(key) => {
                if !tabs.select_main(Some(key.clone())) {
                    tabs.select_split(Some(&key));
                }
            }
        }
        self.side.switch_thread(thread, tabs);
        if !self.kept.panel_open && self.side.tabs.split_active_key().is_some() {
            self.side.temp_right_open = true;
        }
        self.side.last_kept_tabs = stored;
        if !preserved_pending_subthread {
            self.keep_tabs(cx);
        }
        if let (Some(thread), Some(id)) = (thread, restored_pr) {
            self.cards.put_saved(
                CardId::new(thread, Key::Tool(PULL_REQUEST_PANEL.to_owned())),
                json!({ "looking": { "pr": id } }),
            );
        }
        if let Some(id) = self.active_card_id(window) {
            self.ensure_card(&id, None, quiet, window, cx);
            if let Some(card) = self.cards.get_mut(&id) {
                card.set_quiet(quiet, cx);
            }
            if self.is_on_main_tab() {
                self.let_go_of_page(cx);
            }
        }
        if thread.is_some() {
            self.follow_screens(window, cx);
            self.follow_panels(window, cx);
            self.follow_usage(cx);
            self.follow_space_documents(cx);
            self.things_changed(window, cx);
        }
        if self.has_started(cx) {
            self.show_tab(window, cx);
        } else {
            self.sync_visible_cards(window, cx);
        }
    }

    fn has_started(&self, cx: &App) -> bool {
        let threads = &self.hub.read(cx).index.threads;
        let thread = self.side.thread;
        thread.is_some_and(|thread| !threads.get(&thread).is_some_and(is_starting))
    }

    pub fn side_started(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        if self.side.thread == Some(thread) {
            self.follow_screens(window, cx);
            self.follow_panels(window, cx);
            self.show_tab(window, cx);
        }
    }

    pub fn side_left(&mut self) {
        self.cards.clear();
        self.side.clear_all();
    }

    pub fn side_lost(&mut self) {
        self.side.is_there = Some(false);
        self.side.lost_gateway = true;
    }

    fn side_back(&mut self, worker: Option<DeviceId>, window: &mut Window, cx: &mut Context<Self>) {
        let all_workers = std::mem::take(&mut self.side.lost_gateway);
        self.side.panels.asks_again();
        self.side.space_brief.asks_again();
        self.side.space_memory.asks_again();
        self.side.space_files.asks_again();
        if let Some(look) = &self.side.info_look {
            look.asks_again();
        }
        self.side.following = None;
        let ids: Vec<CardId> = {
            let threads = &self.hub.read(cx).index.threads;
            self.cards
                .iter()
                .filter(|(id, _)| {
                    all_workers
                        || worker.is_some_and(|worker| {
                            threads
                                .get(&id.thread)
                                .is_some_and(|listed| listed.worker == worker)
                        })
                })
                .map(|(id, _)| id.clone())
                .collect()
        };
        for id in ids {
            if let Some(card) = self.cards.get_mut(&id) {
                card.reconnected(window, cx);
            }
        }
        if all_workers && let Some((_, card)) = &mut self.standalone_artifact {
            crate::cards::OpenCard::reconnected(card, window, cx);
        }
    }

    pub fn side_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let online_now = self.hub.read(cx).status == Status::Online;
        let hub_threads: BTreeSet<ThreadId> =
            self.hub.read(cx).index.threads.keys().copied().collect();
        if online_now && !hub_threads.is_empty() {
            let gone: Vec<ThreadId> = self
                .cards
                .iter()
                .map(|(id, _)| id.thread)
                .filter(|thread| !hub_threads.contains(thread))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            for thread in gone {
                self.cards.forget_thread(thread);
                self.side.forget_thread(thread);
            }
        }
        if online_now && self.side.lost_gateway && self.side.thread.is_none() {
            self.side.lost_gateway = false;
            if let Some((_, card)) = &mut self.standalone_artifact {
                crate::cards::OpenCard::reconnected(card, window, cx);
            }
        }
        let Some(thread) = self.side.thread else {
            return;
        };
        self.things_changed(window, cx);
        self.follow_usage(cx);
        self.follow_space_documents(cx);
        let hub = self.hub.read(cx);
        let worker = hub.index.threads.get(&thread).map(|listed| listed.worker);
        let is_online = worker.is_some_and(|id| hub.index.device(id).is_online());
        let is_there = hub.status == Status::Online && is_online;
        if self.side.is_there.replace(is_there) == Some(false) && is_there {
            self.side_back(worker, window, cx);
        }
        self.follow_screens(window, cx);
        self.follow_panels(window, cx);
        self.follow_info(cx);
        self.see_panel(window, cx);
    }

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
        let only = match self.is_side_open()
            || !self.side.tabs.split.is_empty()
            || !self.side.tabs.main.is_empty()
            || self.trying(cx).is_some()
        {
            true => None,
            false => Some(what_opens(index, CHANGE)?.to_owned()),
        };
        Some(GetPanels { thread, only })
    }

    pub(crate) fn follow_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        self.follow_info(cx);
        self.follow_trial(cx);
        self.follow_artifacts(window, cx);
        self.shut_whats_gone(window, cx);
    }

    fn follow_artifacts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.side.thread else {
            self.side.known_thread_artifacts = None;
            return;
        };
        let index_gen = self.hub.read(cx).index.generation();
        if let Some((seen_thread, _, seen_gen, _)) = &self.side.known_thread_artifacts
            && *seen_thread == thread
            && *seen_gen == index_gen
        {
            return;
        }
        let (current, space): (
            Vec<meh_proto::artifact::ArtifactSummary>,
            Option<meh_proto::id::SpaceId>,
        ) = {
            let hub = self.hub.read(cx);
            let space = hub
                .index
                .threads
                .get(&thread)
                .and_then(|listed| listed.target.space());
            let items = meh_client::artifact_store::thread_artifacts(&hub.index, thread)
                .into_iter()
                .cloned()
                .collect();
            (items, space)
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let current_ids: BTreeSet<ArtifactId> = current.iter().map(|s| s.id).collect();
        let newly_created = match &mut self.side.known_thread_artifacts {
            Some((seen_thread, entered_at_ms, seen_gen, seen)) if *seen_thread == thread => {
                *seen_gen = index_gen;
                let min_created_ms = entered_at_ms.saturating_sub(30_000);
                let fresh: Vec<_> = current
                    .into_iter()
                    .filter(|summary| {
                        !seen.contains(&summary.id)
                            && summary.latest_version == 1
                            && summary.created_at_ms >= min_created_ms
                            && match summary.scope {
                                meh_proto::artifact::ArtifactScope::Thread(t) => t == thread,
                                meh_proto::artifact::ArtifactScope::Space(s) => space == Some(s),
                                meh_proto::artifact::ArtifactScope::Project(_)
                                | meh_proto::artifact::ArtifactScope::Global => false,
                            }
                    })
                    .collect();
                *seen = current_ids;
                fresh
            }
            slot => {
                *slot = Some((thread, now_ms, index_gen, current_ids));
                vec![]
            }
        };
        if let Some(first) = newly_created.into_iter().max_by_key(|s| s.updated_at_ms)
            && self.at == At::Thread(thread)
            && !self.is_on_main_tab()
            && !self.is_narrow_workspace(window)
        {
            self.open_split_tab(
                meh_client::tabs::Tab::artifact(&first),
                meh_client::tabs::SplitOpen::Pinned,
                window,
                cx,
            );
        }
    }

    fn follow_info(&mut self, cx: &mut Context<Self>) {
        let next = self
            .is_side_open()
            .then(|| {
                if !self.has_started(cx) {
                    return None;
                }
                if needs_a_newer_gateway(&self.hub.read(cx).index) {
                    return None;
                }
                let panel = self.side.below_tool()?;
                Some(LookAtPanel {
                    thread: self.side.thread?,
                    panel,
                    at: None,
                    page_hash: None,
                    supports_prompt: false,
                    supports_copy: false,
                })
            })
            .flatten();
        let is_new = next.as_ref() != self.side.info_look.as_ref().map(|look| look.of());
        match (&mut self.side.info_look, next) {
            _ if !is_new => {}
            (look, None) => {
                *look = None;
                if self.side.info_view.take().is_some() {
                    cx.notify();
                }
            }
            (Some(look), Some(next)) if look.of().panel == next.panel => look.turns_to(next),
            (look, Some(next)) => {
                *look = Some(self.hub.read(cx).board.shows(next));
                if self.side.info_view.take().is_some() {
                    cx.notify();
                }
            }
        }
        if let Some(look) = &self.side.info_look
            && apply_info_answer(&mut self.side.info_view, look.without_drawing())
        {
            cx.notify();
        }
    }

    pub(super) fn side_trouble(&self, cx: &App) -> Option<String> {
        let is_here = self.is_side_open() && self.has_started(cx);
        let why = self.why_no_views(cx).filter(|_| is_here);
        why.map(|why| sentence(&why))
    }

    pub(super) fn card_trouble(&self, key: &Key, cx: &App) -> Option<String> {
        let needs_views = key.tool().is_some_and(|id| id != TERMINAL);
        let is_here = needs_views && self.has_started(cx);
        let why = self.why_no_views(cx).filter(|_| is_here);
        why.map(|why| sentence(&why))
    }

    pub(super) fn split_why_old(&self, cx: &App) -> Option<String> {
        let id = self.split_card_id()?;
        self.cards.get(&id)?.why_old(cx)
    }

    pub(super) fn side_why_old(&self) -> Option<String> {
        self.side.info_view.as_ref()?;
        let now = self.side.info_look.as_ref()?.without_drawing();
        now.here().and_then(|_| now.why_not())
    }

    fn follow_usage(&mut self, cx: &App) {
        let thread = self.side.thread.filter(|_| self.is_side_open());
        let its = thread.map(|thread| GetThreadUsage { thread });
        self.side.used.are(&self.hub.read(cx).board, its);
    }

    pub(super) fn follow_space_documents(&mut self, cx: &App) {
        let shown = self.is_side_open().then(|| self.space_shown(cx)).flatten();
        let space = shown.as_ref().map(|(space, _)| *space);
        let files_space = shown
            .as_ref()
            .filter(|(_, its)| !its.unavailable)
            .map(|(space, _)| *space);
        let board = &self.hub.read(cx).board;
        self.side
            .space_brief
            .are(board, space.map(|space| GetSpaceBrief { space }));
        self.side
            .space_memory
            .are(board, space.map(|space| GetSpaceMemory { space }));
        self.side.space_files.are(
            board,
            files_space.map(|space| GetSpaceFiles {
                space,
                path: String::new(),
            }),
        );
    }

    pub(super) fn follow_screens(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_started(cx) {
            self.side.following = None;
            return self.see_screens(&[], window, cx);
        }
        let (Some(thread), Some(live)) = (self.side.thread, self.live(cx)) else {
            return;
        };
        if self.side.following.is_some() {
            return;
        }
        self.side.following = Some(cx.spawn_in(window, async move |shell, cx| {
            let mut screens = live.screens(thread);
            while let Some(heard) = screens.news.recv().await {
                let Ok(all) = heard else { continue };
                let seen = shell.update_in(cx, |shell, window, cx| {
                    shell.see_screens(&all, window, cx);
                });
                if seen.is_err() {
                    return;
                }
            }
        }));
    }

    pub(super) fn icon_of_screens(&self, by: &str, cx: &App) -> String {
        match self.tried(cx).filter(|its| its.extension == by) {
            Some(tried) if tried.icon_of_screens.is_empty() => ICON_OF_SCREENS.to_owned(),
            Some(tried) => tried.icon_of_screens.clone(),
            None => self.hub.read(cx).index.state.icon_of_screens(by),
        }
    }

    fn see_screens(&mut self, all: &[OnScreen], window: &mut Window, cx: &mut Context<Self>) {
        let all = all.iter().map(|it| {
            let icon = Some(it.icon.clone()).filter(|icon| ui::has_icon(icon));
            OnScreen {
                icon: icon.unwrap_or_else(|| self.icon_of_screens(&it.by, cx)),
                ..it.clone()
            }
        });
        self.side.on_screen = all.collect();
        let mut tabs_changed = false;
        if let Some(thread) = self.side.thread {
            let open = self.side.on_screen.iter().map(OnScreen::which).collect();
            self.page.update(cx, |page, _| page.has_open(thread, open));
            let before = self.side.tabs.kept();
            let closed = self.side.tabs.shows(&self.side.on_screen);
            tabs_changed = self.side.tabs.kept() != before;
            for key in closed {
                self.leave_closed(&key, window, cx);
            }
            let closed_screens: Vec<CardId> = self
                .cards
                .iter()
                .filter(|(id, _)| {
                    id.thread == thread
                        && matches!(
                            &id.key,
                            Key::Screen { by, id: screen_id }
                                if !self
                                    .side
                                    .on_screen
                                    .iter()
                                    .any(|screen| screen.by == *by && screen.id == *screen_id)
                        )
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in closed_screens {
                self.cards.forget(&id);
            }
        }
        if tabs_changed {
            self.keep_tabs(cx);
        }
        cx.notify();
    }

    pub fn close_right_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_narrow_workspace(window) {
            self.side.clicked = None;
            self.side.subthreads = AllSubthreads::default();
            self.show_narrow_chat(window, cx);
            return;
        }
        self.side.clicked = None;
        self.side.subthreads = AllSubthreads::default();
        self.side.temp_right_open = false;
        self.side.narrow_pane_open = false;
        self.side.is_brief = false;
        if self.kept.panel_open {
            self.keep(cx, |kept| kept.panel_open = false);
        }
        self.sync_visible_cards(window, cx);
        self.follow_usage(cx);
        self.follow_space_documents(cx);
        self.follow_panels(window, cx);
        self.see_if_its_front(window, cx);
        self.read_open(window, cx);
        self.focus_main(window, cx);
        cx.notify();
    }

    pub fn find_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_covered = self.setup.is_some() || self.over.is_some();
        let Some(thread) = self.side.thread.filter(|_| !is_covered) else {
            return;
        };
        let Some(id) = self.that_opens(meh_client::views::FILE, cx) else {
            return;
        };
        self.hub.update(cx, |hub, cx| hub.note_opened(&id, cx));
        self.open_tool(&id, Value::Null, window, cx);
        let card_id = CardId::new(thread, Key::Tool(id));
        self.let_go_of_page(cx);
        if let Some(card) = self.cards.get_mut(&card_id) {
            card.focus_find(window, cx);
        }
        cx.notify();
    }

    pub fn toggle_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_skills(cx);
        if self.side.thread.is_none() || self.over.is_some() || self.setup.is_some() {
            return;
        }
        let terminal = Key::Tool(TERMINAL.to_owned());
        if self.is_on_main_tab() && self.side.tabs.main_at.as_ref() == Some(&terminal) {
            self.close_main_tab(&terminal, window, cx);
        } else if (self.is_right_pane_visible(window)
            && self.side.tabs.split_active_key() == Some(&terminal))
            || (self.is_narrow_workspace(window) && self.narrow_split_key() == Some(&terminal))
        {
            self.close_split_tab(&terminal, window, cx);
        } else if self.side.tabs.has_main(&terminal) {
            self.select_main_tab(Some(terminal), window, cx);
        } else if self.side.tabs.has_split_key(&terminal) {
            self.select_split_tab(&terminal, window, cx);
        } else {
            self.open_tool_pinned(TERMINAL, Value::Null, window, cx);
        }
    }

    pub fn toggle_side_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_change_panels(cx) {
            return;
        }
        if self.is_narrow_workspace(window) {
            if self.is_narrow_overview() && !self.is_on_main_tab() {
                self.show_narrow_chat(window, cx);
            } else {
                self.select_overview(window, cx);
            }
            return;
        }
        if self.is_on_main_tab() {
            self.side.tabs.select_main(None);
            self.side.temp_right_open = false;
            self.keep(cx, |kept| kept.panel_open = true);
            self.keep_tabs(cx);
            self.follow_panels(window, cx);
            self.show_tab(window, cx);
            self.see_if_its_front(window, cx);
            self.read_open(window, cx);
            return;
        }
        if self.is_right_pane_visible(window) {
            self.close_right_pane(window, cx);
        } else {
            self.side.temp_right_open = false;
            self.keep(cx, |kept| kept.panel_open = true);
            self.follow_panels(window, cx);
            self.show_tab(window, cx);
        }
    }

    pub fn move_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_change_panels(cx) {
            return;
        }
        if self.is_on_main_tab() {
            if let Some(key) = self.side.tabs.main_at.clone() {
                self.move_main_tab_to_split(&key, None, window, cx);
            }
            return;
        }
        if self.is_right_pane_visible(window)
            && let Some(key) = self.side.tabs.split_active_key().cloned()
        {
            self.move_split_to_tab(&key, window, cx);
        }
    }

    fn can_change_panels(&self, cx: &App) -> bool {
        self.side.thread.is_some() && self.over.is_none() && !self.is_covered(cx)
    }

    pub fn is_side_open(&self) -> bool {
        self.side.thread.is_some()
            && (self.kept.panel_open || self.side.temp_right_open || self.side.narrow_pane_open)
    }

    pub(crate) fn has_unopened_news(&self, cx: &App) -> bool {
        self.side_news(cx)
            .iter()
            .any(|item| !self.side.tabs.has_any(&item.key))
    }

    pub fn render_side_toggle(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.side.thread?;
        if self.is_narrow_workspace(window) {
            return None;
        }
        let look = look(cx);
        let on_main = self.is_on_main_tab();
        let is_open = self.is_right_pane_visible(window);
        self.side.newest.are_drawn();
        self.side.panels.are_drawn();
        let has_news = !is_open && self.has_unopened_news(cx);
        let label = if on_main {
            "Show chat & right pane"
        } else if is_open {
            "Hide right pane"
        } else {
            "Show right pane"
        };
        let right_toggle = ui::icon_button("side", "panel-right", label, &self.holes, cx)
            .occlude()
            .relative()
            .when(is_open, |btn| btn.bg(look.raise_2).text_color(look.text))
            .when(has_news, |btn| {
                btn.child(
                    ui::dot(look.news)
                        .size(px(7.))
                        .absolute()
                        .top(px(2.))
                        .right(px(2.)),
                )
            })
            .on_click(cx.listener(|shell, _, window, cx| shell.toggle_side_panel(window, cx)));
        if !on_main {
            return Some(right_toggle.into_any_element());
        }
        let dock_key = self.side.tabs.main_at.clone();
        let dock = ui::icon_button(
            "dock-tab",
            "minimize-2",
            "Restore to split",
            &self.holes,
            cx,
        )
        .occlude()
        .relative()
        .child(self.spots.record("dock-tab".into()))
        .on_click(cx.listener(move |shell, _, window, cx| {
            if let Some(key) = &dock_key {
                shell.move_main_tab_to_split(key, None, window, cx);
            }
        }));
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .child(dock)
                .child(right_toggle)
                .into_any_element(),
        )
    }

    pub fn render_right_pane(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.is_right_pane_visible(window) {
            return None;
        }
        self.side.newest.are_drawn();
        self.side.panels.are_drawn();
        if let Some(look) = &self.side.info_look {
            look.now();
        }
        let look = look(cx);
        let width = self.widths(window).right_pane();
        let lit = self.is_side_drop_lit(window, cx);
        let has_split = self.side.tabs.has_split();
        let (header, trial, body) = if !has_split {
            let start = if self.side.subthreads.open {
                px(8.)
            } else {
                px(16.)
            };
            let head = div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .h(px(titlebar::HEADER))
                .pl(start)
                .pr(px(10.))
                .child(self.render_panel_header(cx))
                .into_any_element();
            let body = if self.side.subthreads.open {
                self.render_all_subthreads(layout::CardHost::TitledPane, window, cx)
            } else {
                self.render_overview(layout::CardHost::TitledPane, window, cx)
            };
            (head, None, body)
        } else if let Some(id) = self.split_card_id() {
            let title = self
                .side
                .tabs
                .split_active()
                .map(|tab| tab.name.clone())
                .unwrap_or_default();
            let (body, header_action) = self.render_card(&id, title, width, false, window, cx);
            let why_old = self.split_why_old(cx);
            let bar = self.render_split_bar(width, why_old, header_action, window, cx);
            let trial = self.render_trial(self.side.tabs.split_active_key(), cx);
            (bar, trial, body)
        } else {
            let why_old = self.side_why_old();
            let bar = self.render_split_bar(width, why_old, None, window, cx);
            let body = if self.side.subthreads.open {
                self.render_all_subthreads(layout::CardHost::SplitPane, window, cx)
            } else {
                self.render_overview(layout::CardHost::SplitPane, window, cx)
            };
            (bar, None, body)
        };
        let inner = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(look.panel)
            .rounded(px(8.))
            .overflow_hidden()
            .child(header)
            .children(trial)
            .child(div().flex_1().min_h_0().w_full().child(body));
        Some(
            div()
                .relative()
                .flex_none()
                .w(px(width + GAP * 2.))
                .h_full()
                .p(px(GAP))
                .when(lit, |wrap| {
                    wrap.bg(look.raise_2)
                        .rounded_tr(px(10.))
                        .rounded_br(px(10.))
                })
                .child(inner)
                .child(self.render_edge(ResizeEdge::Split, cx))
                .into_any_element(),
        )
    }

    pub fn render_split_drop_preview(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        if self.is_right_pane_visible(window) || !self.is_side_drop_lit(window, cx) {
            return None;
        }
        let look = look(cx);
        let split_w = self.widths(window).right_pane();
        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(px(split_w + GAP * 2.))
                .p(px(GAP))
                .bg(look.ink)
                .rounded_tr(px(10.))
                .rounded_br(px(10.))
                .child(self.holes.record())
                .child(
                    div()
                        .id("side-drop-zone")
                        .size_full()
                        .rounded(px(8.))
                        .bg(look.raise_2)
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .child(ui::icon("columns-2").size(px(20.)).text_color(look.quiet))
                        .child(
                            div()
                                .text_size(px(14.))
                                .text_color(look.text)
                                .child("Move beside chat"),
                        ),
                )
                .into_any_element(),
        )
    }

    pub fn room_beside(&self, window: &Window) -> f32 {
        self.widths(window).beside_sidebar()
    }

    pub fn is_side_alone(&self, window: &Window) -> bool {
        self.is_on_main_tab() || self.is_narrow_showing_panel(window)
    }

    pub(crate) fn render_main_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.side.newest.are_drawn();
        self.side.panels.are_drawn();
        if let Some(look) = &self.side.info_look {
            look.now();
        }
        let across = f32::from(self.room.get()).max(320.);
        if self.is_on_main_tab()
            && let Some(id) = self.main_card_id()
        {
            let title = self
                .side
                .tabs
                .main_current()
                .map(|tab| tab.name.clone())
                .unwrap_or_default();
            let (body, _) = self.render_card(&id, title, across, true, window, cx);
            let trial = self.render_trial(self.side.tabs.main_at.as_ref(), cx);
            return div()
                .size_full()
                .flex()
                .flex_col()
                .children(trial)
                .child(div().flex_1().min_h_0().w_full().child(body))
                .into_any_element();
        }
        if let Some(key) = self.narrow_split_key().cloned()
            && let Some(thread) = self.side.thread
        {
            let id = CardId::new(thread, key.clone());
            let title = self
                .side
                .tabs
                .split
                .iter()
                .find(|tab| is_same_key(&tab.key, &key))
                .map(|tab| tab.name.clone())
                .unwrap_or_default();
            let (body, _) = self.render_card(&id, title, across, true, window, cx);
            let trial = self.render_trial(Some(&key), cx);
            return div()
                .size_full()
                .flex()
                .flex_col()
                .children(trial)
                .child(div().flex_1().min_h_0().w_full().child(body))
                .into_any_element();
        }
        let body = if self.side.subthreads.open {
            let head = div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .h(px(titlebar::HEADER))
                .pl(px(8.))
                .pr(px(10.))
                .child(self.render_panel_header(cx));
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(head)
                .child(div().flex_1().min_h_0().child(self.render_all_subthreads(
                    layout::CardHost::TitledPane,
                    window,
                    cx,
                )))
                .into_any_element()
        } else {
            self.render_overview(layout::CardHost::MainTab, window, cx)
        };
        div().size_full().child(body).into_any_element()
    }

    fn render_card(
        &mut self,
        id: &CardId,
        title: String,
        width: f32,
        in_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (AnyElement, Option<AnyElement>) {
        let has_trial_trouble = self.has_trial_trouble(&id.key, cx);
        let gateway_trouble = self.card_trouble(&id.key, cx);
        let news = self.side_news(cx);
        let on_screen = self.side.on_screen.clone();
        let holes = self.holes.clone();
        let spots = self.spots.clone();
        let tried_icon = self
            .tried(cx)
            .map(|tried| (tried.extension.clone(), tried.icon_of_screens.clone()));
        let hub = self.hub.clone();
        let icon_of_screens = |by: &str, cx: &App| {
            if let Some((ext, icon)) = &tried_icon
                && ext == by
            {
                return if icon.is_empty() {
                    ICON_OF_SCREENS.to_owned()
                } else {
                    icon.clone()
                };
            }
            hub.read(cx).index.state.icon_of_screens(by)
        };
        let ctx = RenderCardCtx {
            width,
            in_tab,
            holes: &holes,
            spots: &spots,
            title: &title,
            has_trial_trouble,
            gateway_trouble: gateway_trouble.as_deref(),
            news: &news,
            on_screen: &on_screen,
            total_things: self.side.things.total,
            icon_of_screens: &icon_of_screens,
        };
        self.cards.get_mut(id).map_or_else(
            || (div().into_any_element(), None),
            |card| {
                let body = card.render(&ctx, window, cx);
                let action = (!in_tab).then(|| card.header_action(&ctx, cx)).flatten();
                (body, action)
            },
        )
    }
}

fn apply_info_answer(info_view: &mut Option<Arc<Looked>>, now: Shows<Looked>) -> bool {
    match now {
        Shows::Here { answer, .. } => match answer.is {
            Saw::View(_) => {
                if info_view
                    .as_ref()
                    .is_some_and(|shown| Arc::ptr_eq(shown, &answer))
                {
                    false
                } else {
                    *info_view = Some(answer);
                    true
                }
            }
            Saw::Failed(_) => info_view.take().is_some(),
        },
        Shows::Not { .. } => info_view.take().is_some(),
        Shows::NotYet { .. } | Shows::Before { .. } => false,
    }
}

pub(crate) fn image_format(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::Png),
        [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', ..] => Some(ImageFormat::Gif),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(ImageFormat::Webp),
        _ => None,
    }
}

fn menu_lines_from(lines: &[crate::cards::CardMenuLine]) -> Vec<MenuLine> {
    lines
        .iter()
        .map(|line| {
            let run = line.run.clone();
            MenuLine {
                on: line.on,
                danger: line.danger,
                icon: line.icon,
                project_icon: line.project_icon.clone(),
                sits: match line.icon.is_some() || line.project_icon.is_some() {
                    true => Sits::First,
                    false => Sits::default(),
                },
                ..MenuLine::new(line.label.clone(), move |_, window, cx| {
                    run(window, cx);
                })
            }
        })
        .collect()
}

pub(crate) fn confirm_card(
    shell: &mut Shell,
    question: String,
    button: String,
    reply: tokio::sync::oneshot::Sender<()>,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let reply = std::cell::RefCell::new(Some(reply));
    let run = then(move |_, _, _| {
        if let Some(reply) = reply.take() {
            let _ = reply.send(());
        }
    });
    shell.confirm(question, "", &button, run, window, cx);
}

impl Shell {
    fn open_export_artifact_dialog(
        &mut self,
        summary: meh_proto::artifact::ArtifactSummary,
        files: std::collections::BTreeMap<String, Vec<u8>>,
        state: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let include_state =
            crate::overlays::DialogOption::off("Include current saved data".to_owned());
        let opt = include_state.clone();
        let name = summary.name.clone();
        let filename = format!(
            "{}.html",
            name.chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ') {
                        c
                    } else {
                        '-'
                    }
                })
                .collect::<String>()
                .trim()
        );
        let filename = if filename == ".html" {
            "artifact.html".to_owned()
        } else {
            filename
        };
        self.confirm_with(
            format!("Export “{name}” as HTML?"),
            "Saves a standalone HTML file with local assets inlined.",
            vec![],
            "Export…",
            then(move |shell, window, cx| {
                let html = meh_client::artifact_store::export_artifact_html(
                    &summary,
                    &files,
                    opt.is_on().then_some(&state),
                );
                let home = std::env::home_dir().unwrap_or_default();
                let downloads = home.join("Downloads");
                let starts_in = if downloads.is_dir() { downloads } else { home };
                let asked = cx.prompt_for_new_path(&starts_in, Some(&filename));
                let saved_name = filename.clone();
                let bytes = html.into_bytes();
                cx.spawn_in(window, async move |this, cx| {
                    let chosen = match asked.await {
                        Ok(Ok(path)) => path,
                        _ => None,
                    };
                    let Some(path) = chosen else {
                        return;
                    };
                    let written = cx
                        .background_executor()
                        .spawn(async move { std::fs::write(&path, &bytes) })
                        .await;
                    let _ = this.update(cx, |shell, cx| match written {
                        Ok(()) => shell.done_unseen(format!("Saved {saved_name}"), cx),
                        Err(err) => shell.cant(format!("Couldn't save {saved_name}: {err}"), cx),
                    });
                })
                .detach();
                let _ = shell;
            }),
            window,
            cx,
        );
        self.offer_option(include_state);
    }

    fn open_artifact_restore_dialog(
        &mut self,
        req: &crate::cards::ArtifactRestoreRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let artifact = req.artifact;
        let version = &req.version;
        let latest_version = req.latest_version;
        let current_schema_version = req.current_schema_version;
        let current_state_rev = req.current_state_rev;
        let on_restored = req.on_restored.clone();
        let schema_differs = version.state_schema_version != current_schema_version;
        let has_checkpoint = version.state_checkpoint_hash.is_some();
        let target_ver = version.version;
        if schema_differs && !has_checkpoint {
            self.cant(
                format!(
                    "Version {target_ver} uses schema v{} (current is v{current_schema_version}) and has no saved data checkpoint to restore.",
                    version.state_schema_version
                ),
                cx,
            );
            return;
        }
        let run_restore = |action: meh_link::api::artifacts::ManageArtifactAction,
                           on_restored: crate::cards::MenuRun| {
            then(move |shell, window, cx| {
                let Some(link) = shell.link(cx) else {
                    shell.cant("Not connected to gateway.", cx);
                    return;
                };
                let action = action.clone();
                let on_restored = on_restored.clone();
                cx.spawn_in(window, async move |this, cx| {
                    let res = link
                        .tell(meh_link::api::artifacts::ManageArtifact { artifact, action })
                        .await;
                    let _ = this.update_in(cx, |shell, window, cx| match res {
                        Ok(_) => {
                            on_restored(window, cx);
                            shell.done_unseen(format!("Restored version {target_ver}"), cx);
                        }
                        Err(err) => shell.cant(err.to_string(), cx),
                    });
                })
                .detach();
            })
        };
        let restore_code = meh_link::api::artifacts::ManageArtifactAction::RestoreVersion {
            version: target_ver,
            expected_version: Some(latest_version),
        };
        let restore_checkpoint =
            meh_link::api::artifacts::ManageArtifactAction::RestoreCheckpoint {
                version: target_ver,
                expected_version: Some(latest_version),
                expected_state_rev: Some(current_state_rev),
            };
        if schema_differs {
            self.confirm(
                format!("Restore version {target_ver}?"),
                format!(
                    "Saved data schema changed (v{} → v{current_schema_version}), so code-only restore isn't safe. Restore both code and saved data from the v{target_ver} checkpoint?",
                    version.state_schema_version
                ),
                "Restore code & saved data",
                run_restore(restore_checkpoint, on_restored),
                window,
                cx,
            );
        } else {
            let body = if has_checkpoint {
                format!(
                    "Restore code from v{target_ver} (keeping your current saved data), or restore both code and saved data from the v{target_ver} checkpoint."
                )
            } else {
                format!("Restore code from v{target_ver}. Your current saved data stays as is.")
            };
            self.confirm(
                format!("Restore version {target_ver}?"),
                body,
                "Restore code only",
                run_restore(restore_code, on_restored.clone()),
                window,
                cx,
            );
            if has_checkpoint {
                self.offer_extra_action(
                    "Restore code & data",
                    run_restore(restore_checkpoint, on_restored),
                );
            }
        }
    }

    fn open_artifact_prompt_dialog(
        &mut self,
        active_thread: Option<ThreadId>,
        origin: meh_proto::artifact::ArtifactMessageOrigin,
        text: String,
        title: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        enum Dest {
            Thread(ThreadId),
            New(Option<meh_proto::thread::ThreadTarget>),
        }
        let (labels, dests, subtitle): (Vec<String>, Vec<Dest>, String) = {
            let hub = self.hub.read(cx);
            let scope = hub.index.artifacts.get(&origin.artifact).map(|s| s.scope);
            let new_for_space = |space_id| {
                hub.index.spaces.get(&space_id).and_then(|sp| {
                    (sp.linked_projects.len() == 1)
                        .then(|| sp.linked_projects.iter().next().copied())
                        .flatten()
                })
            };
            match scope {
                Some(meh_proto::artifact::ArtifactScope::Space(space_id)) => {
                    let space_thread = hub.index.spaces.get(&space_id).map(|s| s.thread_id);
                    let mut labels = Vec::new();
                    let mut dests = Vec::new();
                    if let Some(tid) = space_thread {
                        labels.push("Space thread".to_owned());
                        dests.push(Dest::Thread(tid));
                    }
                    let linked_project = new_for_space(space_id);
                    let new_label = match linked_project {
                        Some(pid) => format!(
                            "New thread in {}",
                            meh_client::project_name(&hub.index, pid)
                        ),
                        None => "New thread".to_owned(),
                    };
                    labels.push(new_label);
                    dests.push(Dest::New(linked_project.map(Into::into)));
                    (labels, dests, format!("About “{}”", origin.name))
                }
                Some(meh_proto::artifact::ArtifactScope::Thread(thread_id)) => {
                    let target_thread = active_thread.unwrap_or(thread_id);
                    let listed = hub.index.threads.get(&target_thread);
                    let space_id = listed.and_then(|l| l.target.space());
                    let (new_target, new_label) = match listed.map(|l| l.target) {
                        Some(meh_proto::thread::ThreadTarget::Space(sid)) => {
                            let pid = new_for_space(sid);
                            let label = match pid {
                                Some(pid) => format!(
                                    "New thread in {}",
                                    meh_client::project_name(&hub.index, pid)
                                ),
                                None => "New thread".to_owned(),
                            };
                            (pid.map(Into::into), label)
                        }
                        other => (other, "New thread".to_owned()),
                    };
                    let existing_label = if space_id.is_some() {
                        "Space thread".to_owned()
                    } else {
                        "This thread".to_owned()
                    };
                    (
                        vec![existing_label, new_label],
                        vec![Dest::Thread(target_thread), Dest::New(new_target)],
                        format!("About “{}”", origin.name),
                    )
                }
                Some(meh_proto::artifact::ArtifactScope::Project(project_id)) => {
                    let pname = meh_client::project_name(&hub.index, project_id);
                    let mut labels = Vec::new();
                    let mut dests = Vec::new();
                    if let Some(tid) = active_thread {
                        labels.push("This thread".to_owned());
                        dests.push(Dest::Thread(tid));
                    }
                    labels.push(format!("New thread in {pname}"));
                    dests.push(Dest::New(Some(project_id.into())));
                    (labels, dests, format!("About “{}”", origin.name))
                }
                Some(meh_proto::artifact::ArtifactScope::Global) | None => {
                    let mut labels = Vec::new();
                    let mut dests = Vec::new();
                    if let Some(tid) = active_thread {
                        labels.push("This thread".to_owned());
                        dests.push(Dest::Thread(tid));
                    }
                    labels.push("New thread".to_owned());
                    dests.push(Dest::New(None));
                    (labels, dests, format!("About “{}”", origin.name))
                }
            }
        };
        let choice = (labels.len() > 1).then(|| crate::overlays::DialogChoice::new(labels, 0));
        let chosen = choice.clone();
        self.ask_prompt(
            title,
            subtitle,
            "What should the agent do?",
            &text,
            "Send",
            choice,
            move |shell, typed, window, cx| {
                let idx = chosen.as_ref().map_or(0, |c| c.selected());
                match dests.get(idx) {
                    Some(Dest::Thread(tid)) => {
                        let thread = *tid;
                        let on_tab = shell.has_active_tab();
                        if shell.at != At::Thread(thread) {
                            shell.go(At::Thread(thread), window, cx);
                        }
                        let sent = shell.page.update(cx, |page, cx| {
                            page.with_board(cx, |conversation, board| {
                                conversation.write_artifact_message(
                                    board,
                                    thread,
                                    origin.clone(),
                                    typed.clone(),
                                    None,
                                    !on_tab,
                                )
                            })
                        });
                        if sent.is_some() {
                            if let Some(target) = shell
                                .hub
                                .read(cx)
                                .index
                                .threads
                                .get(&thread)
                                .map(|l| l.target)
                            {
                                shell.remember_project(target, cx);
                            }
                            shell.done_unseen("Sent", cx);
                            crate::overlays::Answer::Done
                        } else {
                            crate::overlays::Answer::Not(
                                "Couldn't send to this thread right now.".to_owned(),
                            )
                        }
                    }
                    Some(Dest::New(target)) => {
                        let has_unrelated_draft = {
                            let hub = shell.hub.read(cx);
                            let existing = hub.board.drafts().text(&meh_client::drafts::Of::New);
                            let existing_origin = hub
                                .board
                                .drafts()
                                .artifact_origin(&meh_client::drafts::Of::New);
                            !existing.trim().is_empty()
                                && existing_origin
                                    .is_none_or(|prev| prev.artifact != origin.artifact)
                        };
                        if has_unrelated_draft {
                            return crate::overlays::Answer::Not(
                                "Clear or send your existing new-thread draft first.".to_owned(),
                            );
                        }
                        shell.go(At::New(*target), window, cx);
                        shell.hub.update(cx, |hub, cx| {
                            hub.board.prefill_artifact_message(
                                &meh_client::drafts::Of::New,
                                origin.clone(),
                                &typed,
                            );
                            cx.notify();
                        });
                        shell.follow_draft(window, cx);
                        shell.composer.focus(window, cx);
                        crate::overlays::Answer::Done
                    }
                    None => crate::overlays::Answer::Done,
                }
            },
            window,
            cx,
        );
    }

    pub(crate) fn notify_artifact_archived(
        &mut self,
        artifact: ArtifactId,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let restore = then(move |shell, window, cx| {
            let Some(link) = shell.link(cx) else {
                shell.cant("Not connected to gateway.", cx);
                return;
            };
            cx.spawn_in(window, async move |this, cx| {
                let res = link
                    .tell(meh_link::api::artifacts::ManageArtifact {
                        artifact,
                        action: meh_link::api::artifacts::ManageArtifactAction::RestoreArchived,
                    })
                    .await;
                let _ = this.update(cx, |shell, cx| match res {
                    Ok(_) => shell.done_unseen("Restored artifact", cx),
                    Err(err) => shell.cant(err.to_string(), cx),
                });
            })
            .detach();
        });
        self.done_with_action(format!("Archived {name}"), None, "Undo", restore, cx);
    }

    pub(crate) fn archive_artifact(
        &mut self,
        artifact: ArtifactId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else {
            self.cant("Not connected to gateway.", cx);
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let res = link
                .tell(meh_link::api::artifacts::ManageArtifact {
                    artifact,
                    action: meh_link::api::artifacts::ManageArtifactAction::Archive,
                })
                .await;
            let _ = this.update(cx, |shell, cx| match res {
                Ok(_) => shell.notify_artifact_archived(artifact, name, cx),
                Err(err) => shell.cant(err.to_string(), cx),
            });
        })
        .detach();
    }

    pub(crate) fn confirm_delete_artifact(
        &mut self,
        artifact: ArtifactId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_removal(
            format!("Delete “{name}”?"),
            "This artifact, its version history, and saved data are gone for good.",
            vec![],
            "Delete artifact",
            then(move |shell, window, cx| {
                let Some(link) = shell.link(cx) else {
                    shell.cant("Not connected to gateway.", cx);
                    return;
                };
                cx.spawn_in(window, async move |this, cx| {
                    let res = link
                        .tell(meh_link::api::artifacts::DeleteArtifact { artifact })
                        .await;
                    let _ = this.update(cx, |shell, cx| match res {
                        Ok(()) => shell.done_unseen("Deleted artifact", cx),
                        Err(err) => shell.cant(err.to_string(), cx),
                    });
                })
                .detach();
            }),
            window,
            cx,
        );
    }

    pub fn open_artifact_from_tool(
        &mut self,
        thread: ThreadId,
        artifact: meh_proto::id::ArtifactId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.at != At::Thread(thread)
            || self.is_on_main_tab()
            || self.is_narrow_workspace(window)
        {
            return;
        }
        let Some(summary) = self.hub.read(cx).index.artifacts.get(&artifact).cloned() else {
            return;
        };
        if summary.archived_at_ms.is_some() {
            return;
        }
        self.open_split_tab(
            meh_client::tabs::Tab::artifact(&summary),
            meh_client::tabs::SplitOpen::Pinned,
            window,
            cx,
        );
    }

    pub fn open_artifact_from_place(
        &mut self,
        artifact: meh_proto::id::ArtifactId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(_) = self.hub.read(cx).index.artifacts.get(&artifact) else {
            return;
        };
        self.go(At::Artifact(artifact), window, cx);
    }

    pub fn sync_standalone_artifact(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let At::Artifact(artifact) = self.at {
            let matches_existing = self
                .standalone_artifact
                .as_ref()
                .is_some_and(|(id, _)| *id == artifact);
            if !matches_existing {
                if let Some((_, mut prev)) = self.standalone_artifact.take() {
                    crate::cards::OpenCard::hidden(&mut prev, window, cx);
                }
                let args = OpenCardArgs {
                    hub: self.hub.clone(),
                    main_page: self.page.clone(),
                    holes: self.holes.clone(),
                    spots: self.spots.clone(),
                    tab: None,
                    file_meta: None,
                    on_screen: &[],
                    total_things: 0,
                    saved: None,
                    initial_at: None,
                    quiet: false,
                    in_tab: true,
                };
                let card = crate::cards::artifact::ArtifactCard::open_standalone(
                    artifact, args, window, cx,
                );
                self.standalone_artifact = Some((artifact, card));
            }
            let can_show = self.window_can_show_cards(window, cx);
            if let Some((_, card)) = &mut self.standalone_artifact {
                if can_show {
                    crate::cards::OpenCard::shown(card, window, cx);
                } else {
                    crate::cards::OpenCard::hidden(card, window, cx);
                }
            }
        } else if let Some((_, card)) = &mut self.standalone_artifact {
            crate::cards::OpenCard::hidden(card, window, cx);
        }
    }

    pub fn start_thread_for_artifact(
        &mut self,
        artifact: meh_proto::id::ArtifactId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(summary) = self.hub.read(cx).index.artifacts.get(&artifact).cloned() else {
            return;
        };
        let mention = meh_client::artifact_mentions::format_mention(&summary);
        match summary.scope {
            meh_proto::artifact::ArtifactScope::Thread(thread) => {
                if self.hub.read(cx).index.threads.contains_key(&thread) {
                    let tab = meh_client::tabs::Tab::artifact(&summary);
                    self.go_and_open(thread, tab, false, window, cx);
                }
            }
            meh_proto::artifact::ArtifactScope::Space(space) => {
                let space_thread = self
                    .hub
                    .read(cx)
                    .index
                    .spaces
                    .get(&space)
                    .map(|s| s.thread_id);
                if let Some(thread) = space_thread
                    && self.hub.read(cx).index.threads.contains_key(&thread)
                {
                    let tab = meh_client::tabs::Tab::artifact(&summary);
                    self.go_and_open(thread, tab, false, window, cx);
                }
            }
            meh_proto::artifact::ArtifactScope::Project(project) => {
                self.go(At::New(Some(project.into())), window, cx);
                self.hub.update(cx, |hub, cx| {
                    let current = hub
                        .board
                        .drafts()
                        .text(&meh_client::drafts::Of::New)
                        .to_owned();
                    if current.trim().is_empty() {
                        hub.types(&meh_client::drafts::Of::New, &mention, cx);
                    }
                });
                self.follow_draft(window, cx);
                self.composer.focus(window, cx);
            }
            meh_proto::artifact::ArtifactScope::Global => {
                self.go(At::New(None), window, cx);
                self.hub.update(cx, |hub, cx| {
                    let current = hub
                        .board
                        .drafts()
                        .text(&meh_client::drafts::Of::New)
                        .to_owned();
                    if current.trim().is_empty() {
                        hub.types(&meh_client::drafts::Of::New, &mention, cx);
                    }
                });
                self.follow_draft(window, cx);
                self.composer.focus(window, cx);
            }
        }
    }

    pub(crate) fn render_standalone_artifact_top_actions(
        &self,
        artifact: meh_proto::id::ArtifactId,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (title, open_parent_meta) = {
            let index = &self.hub.read(cx).index;
            let summary = index.artifacts.get(&artifact)?;
            let parent = match summary.scope {
                meh_proto::artifact::ArtifactScope::Space(space_id) => index
                    .spaces
                    .get(&space_id)
                    .filter(|s| index.threads.contains_key(&s.thread_id))
                    .map(|s| {
                        let name = if s.name.is_empty() {
                            "Space".to_owned()
                        } else {
                            s.name.clone()
                        };
                        let tip = format!("Open in {name}");
                        (name, tip)
                    }),
                meh_proto::artifact::ArtifactScope::Thread(thread_id) => {
                    index.threads.get(&thread_id).map(|l| {
                        let name = if l.summary.title.is_empty() {
                            "Thread".to_owned()
                        } else {
                            l.summary.title.clone()
                        };
                        let tip = format!("Open in {name}");
                        (name, tip)
                    })
                }
                meh_proto::artifact::ArtifactScope::Project(project_id) => {
                    let name = meh_client::project_name(index, project_id);
                    Some(("New thread".to_owned(), format!("Start a thread in {name}")))
                }
                meh_proto::artifact::ArtifactScope::Global => {
                    Some(("New thread".to_owned(), "Start a new thread".to_owned()))
                }
            };
            (summary.name.clone(), parent)
        };
        let look = look(cx);
        let icon_of_screens = |_: &str, _: &App| "monitor".to_owned();
        let ctx = RenderCardCtx {
            width: f32::from(self.room.get()),
            in_tab: true,
            holes: &self.holes,
            spots: &self.spots,
            title: &title,
            has_trial_trouble: false,
            gateway_trouble: None,
            news: &[],
            on_screen: &[],
            total_things: 0,
            icon_of_screens: &icon_of_screens,
        };
        let actions = self
            .standalone_artifact
            .as_ref()
            .filter(|(id, _)| *id == artifact)
            .and_then(|(_, card)| crate::cards::OpenCard::header_action(card, &ctx, cx));
        let open_parent = open_parent_meta.map(|(open_label, open_tooltip)| {
            crate::ui_inspector::Named::named(
                ui::button("standalone-open-parent", "", ui::Weight::Quiet, cx),
                open_label.clone(),
            )
            .occlude()
            .min_w_0()
            .flex_shrink(1.)
            .max_w(px(180.))
            .text_color(look.quiet)
            .tooltip(ui::tip(open_tooltip, &self.holes))
            .child(div().min_w_0().truncate().child(open_label))
            .child(
                ui::icon("arrow-up-right")
                    .size(px(12.))
                    .flex_none()
                    .text_color(look.quiet),
            )
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.start_thread_for_artifact(artifact, window, cx);
            }))
        });
        Some(
            div()
                .occlude()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(4.))
                .children(open_parent)
                .children(actions)
                .into_any_element(),
        )
    }

    pub fn render_standalone_artifact(
        &mut self,
        artifact: meh_proto::id::ArtifactId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = self
            .hub
            .read(cx)
            .index
            .artifacts
            .get(&artifact)
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "Artifact".to_owned());
        let icon_of_screens = |_: &str, _: &App| "monitor".to_owned();
        let ctx = RenderCardCtx {
            width: f32::from(self.room.get()),
            in_tab: true,
            holes: &self.holes,
            spots: &self.spots,
            title: &title,
            has_trial_trouble: false,
            gateway_trouble: None,
            news: &[],
            on_screen: &[],
            total_things: 0,
            icon_of_screens: &icon_of_screens,
        };
        let body = self
            .standalone_artifact
            .as_mut()
            .filter(|(id, _)| *id == artifact)
            .map(|(_, card)| crate::cards::OpenCard::render(card, &ctx, window, cx))
            .unwrap_or_else(|| {
                ui::quiet("Artifact not found.", cx)
                    .p(px(24.))
                    .into_any_element()
            });
        div().size_full().child(body).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn switching_threads_keeps_overview_scroll_per_thread() {
        let [first, second] = [1, 2].map(ThreadId::made_at);
        let mut side = Side::default();
        side.switch_thread(Some(first), Tabs::default());
        side.overview_scroll.set_offset(point(px(0.), px(-140.)));
        side.prints.insert("task-1".into());

        side.switch_thread(Some(second), Tabs::default());
        assert_eq!(side.overview_scroll.offset().y, px(0.));
        assert!(side.prints.is_empty());

        side.switch_thread(Some(first), Tabs::default());
        assert_eq!(side.overview_scroll.offset().y, px(-140.));
        assert!(side.prints.contains("task-1"));
    }

    #[test]
    fn only_the_latest_overviews_are_remembered() {
        let all: Vec<_> = (0..=MOST_OVERVIEWS as u64).map(ThreadId::made_at).collect();
        let mut side = Side::default();
        for thread in &all {
            side.switch_thread(Some(*thread), Tabs::default());
            side.prints.insert(format!("t-{thread}"));
        }
        side.switch_thread(None, Tabs::default());
        assert_eq!(side.overviews.len(), MOST_OVERVIEWS);
        side.switch_thread(Some(all[0]), Tabs::default());
        assert!(side.prints.is_empty(), "oldest overview was evicted");
        side.switch_thread(Some(all[MOST_OVERVIEWS]), Tabs::default());
        assert!(side.prints.contains(&format!("t-{}", all[MOST_OVERVIEWS])));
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
    fn overview_info_clears_on_failure_and_keeps_during_refresh() {
        let ok = Arc::new(Looked {
            is: Saw::View(Box::new(View::Text {
                text: "facts".into(),
            })),
            around: Default::default(),
            from: "a".into(),
            as_of: "1".into(),
            page: None,
        });
        let failed = Arc::new(Looked {
            is: Saw::Failed("gone".into()),
            around: Default::default(),
            from: "a".into(),
            as_of: "2".into(),
            page: None,
        });
        let mut info_view = None;
        assert!(apply_info_answer(
            &mut info_view,
            Shows::Here {
                answer: ok.clone(),
                is: meh_client::query::Fresh::Now,
            },
        ));
        assert!(info_view.is_some());
        assert!(!apply_info_answer(
            &mut info_view,
            Shows::NotYet { is_slow: false },
        ));
        assert!(info_view.is_some());
        assert!(apply_info_answer(
            &mut info_view,
            Shows::Here {
                answer: failed,
                is: meh_client::query::Fresh::Now,
            },
        ));
        assert!(info_view.is_none());

        assert!(apply_info_answer(
            &mut info_view,
            Shows::Here {
                answer: ok,
                is: meh_client::query::Fresh::Now,
            },
        ));
        assert!(apply_info_answer(
            &mut info_view,
            Shows::Not {
                why: "offline".into(),
            },
        ));
        assert!(info_view.is_none());
    }
}
