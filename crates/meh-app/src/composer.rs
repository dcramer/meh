mod folded;
mod lists;
mod render;
mod send;
mod skills;
#[cfg(test)]
mod tests;

use crate::{
    draft_field::DraftTextarea,
    panel::Region,
    shell::{At, Shell},
    ui::Spots,
};
use gpui_kit::{
    component::input::{InputEvent, TextareaState},
    *,
};
use meh_client::tabs::Pane;
use meh_client::{
    attachments,
    column::Column,
    compose::{self, Start},
    drafts::{Attached, Of},
    formatting,
    provider_keys::{could_start_with, has_a_model_on},
    spaces,
    speech::{TranscriptBuffer, Vocabulary},
};
use meh_link::{api::threads::StopThread, shared::Where};
use meh_proto::{
    event::ModelChoice,
    id::{DeviceId, FileId, ProfileId, SpaceId, ThreadId},
    thread::ThreadTarget,
};
use std::{
    cell::Cell,
    collections::BTreeMap,
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

const MOST_ROWS: usize = 14;
const REPEAT_FOLLOWS_RELEASE_WITHIN: Duration = Duration::from_millis(40);
const FIRST_REPEAT_WITHIN: Duration = Duration::from_millis(1200);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AmbientSuppressionKey {
    Artifact(meh_proto::id::ArtifactId),
    File(String),
    Block(meh_proto::shown_item::ShownItemRef),
    Other(meh_proto::event::ReplyTarget),
}

pub(crate) fn ambient_suppression_key(
    target: &meh_proto::event::ReplyTarget,
) -> AmbientSuppressionKey {
    match target {
        meh_proto::event::ReplyTarget::Artifact { id, .. } => AmbientSuppressionKey::Artifact(*id),
        meh_proto::event::ReplyTarget::File { path, .. } => {
            AmbientSuppressionKey::File(path.clone())
        }
        meh_proto::event::ReplyTarget::Block { at, .. } => AmbientSuppressionKey::Block(*at),
        other => AmbientSuppressionKey::Other(other.clone()),
    }
}

#[derive(Default)]
pub struct PromptEnterGuard {
    armed_at: Option<Instant>,
    pressed_at: Option<Instant>,
    released_since_arm: bool,
    released_at: Option<Instant>,
}

impl PromptEnterGuard {
    pub fn arm(&mut self, now: Instant) {
        self.armed_at = Some(now);
        self.released_since_arm = false;
    }

    pub fn release_enter(&mut self, now: Instant) {
        self.pressed_at = None;
        self.released_at = Some(now);
        if self.armed_at.is_some() {
            self.released_since_arm = true;
        }
    }

    pub fn mark_held(&mut self, now: Instant) {
        self.pressed_at = Some(now);
    }

    pub fn on_non_enter(&mut self) {
        self.on_mouse_down();
        self.pressed_at = None;
    }

    pub fn on_mouse_down(&mut self) {
        self.armed_at = None;
        self.released_since_arm = false;
    }

    pub fn blocks_action(&mut self, now: Instant, in_prompt_context: bool) -> bool {
        if self.armed_at.is_none() && !in_prompt_context {
            return false;
        }
        let may_repeat = |at: Instant| now.duration_since(at) < FIRST_REPEAT_WITHIN;
        let may_have_opened_it = self.armed_at.filter(|_| !self.released_since_arm);
        let is_down =
            self.pressed_at.is_some_and(may_repeat) || may_have_opened_it.is_some_and(may_repeat);
        let repeat_after_release = self
            .released_at
            .is_some_and(|at| now.duration_since(at) < REPEAT_FOLLOWS_RELEASE_WITHIN);
        if is_down || repeat_after_release {
            self.pressed_at = Some(now);
            return true;
        }
        self.armed_at = None;
        self.released_since_arm = false;
        self.pressed_at = Some(now);
        false
    }
}

pub fn is_plain_enter(keystroke: &Keystroke) -> bool {
    keystroke.key == "enter"
        && !keystroke.modifiers.shift
        && !keystroke.modifiers.control
        && !keystroke.modifiers.platform
        && !keystroke.modifiers.alt
}

pub fn is_submit_enter(keystroke: &Keystroke) -> bool {
    keystroke.key == "enter"
        && !keystroke.modifiers.shift
        && !keystroke.modifiers.alt
        && if cfg!(target_os = "macos") {
            keystroke.modifiers.platform && !keystroke.modifiers.control
        } else {
            keystroke.modifiers.control && !keystroke.modifiers.platform
        }
}

#[derive(Clone)]
struct Card {
    label: String,
    picture: Option<Arc<Image>>,
}

pub struct Composer {
    pub(crate) spots: Spots,
    pub(crate) bounds: Region,
    pub(crate) room: Rc<Cell<Pixels>>,
    pub(crate) under: Rc<Cell<Pixels>>,
    pub(crate) chips: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) can_join: bool,
    input: DraftTextarea,
    placeholder: String,
    cards: BTreeMap<FileId, Option<Card>>,
    start: Start,
    added: Option<ProfileId>,
    pub(crate) untouched: Option<String>,
    pub(crate) skills: skills::Skills,
}

impl Composer {
    pub fn new(pane: Pane, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, MOST_ROWS)
                .submit_on_enter(true)
        });
        cx.subscribe_in(
            &field,
            window,
            move |shell, field, event, window, cx| match event {
                InputEvent::Focus => shell.composes_in(pane),
                InputEvent::Change => {
                    field.update(cx, lists::sync);
                    shell.composer_changed(pane, cx);
                    shell.offer_skills(pane, window, cx);
                }
                InputEvent::PressEnter {
                    secondary: true, ..
                } => field.update(cx, |field, cx| {
                    let text = field.value();
                    match compose::newline(&text, field.selected_range()) {
                        Some(edit) if field.selections().len() == 1 => {
                            field.set_selected_range(edit.replace, cx);
                            field.replace(edit.insert, window, cx);
                        }
                        _ => field.replace("\n", window, cx),
                    }
                }),
                InputEvent::PressEnter { shift: true, .. } => field.update(cx, |field, cx| {
                    if field.selections().len() != 1 {
                        return;
                    }
                    let text = field.value();
                    if let Some(edit) = compose::after_newline(&text, field.cursor()) {
                        field.set_selected_range(edit.replace, cx);
                        field.replace(edit.insert, window, cx);
                    }
                }),
                InputEvent::PressEnter { shift: false, .. } => {
                    if !shell.blocks_prompt_enter() {
                        shell.send(pane, window, cx);
                    }
                }
                _ => {}
            },
        )
        .detach();
        cx.observe_in(&field, window, move |shell, _, window, cx| {
            if shell.composer_in_mut(pane).input.note_composition(cx) {
                shell.follow_draft(pane, window, cx);
            }
            shell.follow_what_you_type(pane, cx);
        })
        .detach();
        Self {
            spots: Spots::default(),
            bounds: Region::default(),
            room: Rc::default(),
            under: Rc::default(),
            chips: Rc::default(),
            can_join: true,
            input: DraftTextarea::new(field),
            placeholder: String::new(),
            cards: BTreeMap::new(),
            start: Start::default(),
            added: None,
            untouched: None,
            skills: skills::Skills::default(),
        }
    }

    pub fn start(&self) -> &Start {
        &self.start
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Shell>) {
        self.input.focus(window, cx);
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.input.is_focused(window, cx)
    }

    pub fn value(&self, cx: &App) -> SharedString {
        self.input.value(cx)
    }

    pub fn selected_range(&self, cx: &App) -> Range<usize> {
        self.input.field().read(cx).selected_range()
    }

    pub fn move_cursor_to_end(&self, cx: &mut App) {
        self.input.move_cursor_to_end(cx);
    }

    pub fn apply_transcript(
        &self,
        written: &mut TranscriptBuffer,
        said: &str,
        words: &Vocabulary,
        window: &mut Window,
        cx: &mut App,
    ) {
        let field = self.input.field().clone();
        field.update(cx, |field, cx| {
            let selected = field.selected_range();
            let edit = written.write(said, words, &field.value(), selected.end);
            if edit.replace.is_empty() && edit.with.is_empty() {
                return;
            }
            field.set_selected_range(edit.replace.clone(), cx);
            field.replace(edit.with.clone(), window, cx);
            if let Some(selected) = edit.moves(selected) {
                field.set_selected_range(selected, cx);
            }
        });
    }

    pub(crate) fn field(&self) -> &Entity<TextareaState> {
        self.input.field()
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn field_for_test(&self) -> &Entity<TextareaState> {
        self.input.field()
    }
}

pub fn draft_of(at: At) -> Option<Of> {
    match at {
        At::Thread(thread) => Some(Of::Thread(thread)),
        At::New(_) => Some(Of::New),
        _ => None,
    }
}

fn card(file: &Attached) -> Card {
    let format = attachments::picture(&file.name).and_then(ImageFormat::from_mime_type);
    let is_read = format.is_some() || file.name == attachments::PASTED;
    let read = is_read.then(|| file.read().unwrap_or_default());
    let read = read.unwrap_or_default();
    let label = match &*file.name {
        attachments::PASTED => {
            let lines = String::from_utf8_lossy(&read).lines().count();
            format!("Pasted text, {}", formatting::count(lines as u64, "line"))
        }
        name => name.to_owned(),
    };
    Card {
        label,
        picture: format.map(|format| Arc::new(Image::from_bytes(format, read))),
    }
}

impl Shell {
    pub fn composer_changed(&mut self, pane: Pane, cx: &mut Context<Self>) {
        let Some(of) = draft_of(self.at_in(pane)) else {
            return;
        };
        let hub = self.hub.clone();
        let composer = self.composer_in_mut(pane);
        let Some(text) = composer.input.sync_to_draft(&of, &hub, cx) else {
            return;
        };
        if of == Of::New && !text.is_empty() {
            self.tips.update(cx, |tips, cx| tips.stay(cx));
        }
        cx.notify();
    }

    pub fn fill_composer(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        let Some(of) = draft_of(self.at_in(pane)) else {
            return;
        };
        let hub = self.hub.read(cx);
        let draft = hub.drafts().text(&of).to_owned();
        if let At::New(project) = self.at_in(pane) {
            let start = project.map_or_else(Start::default, |target| {
                Start::usual(&hub.index, target, hub.prefs.last_place_of(target))
            });
            let composer = self.composer_in_mut(pane);
            (composer.added, composer.start) = (None, start);
        }
        let fewest_rows = if matches!(self.at_in(pane), At::New(_)) {
            3
        } else {
            1
        };
        self.composer_in(pane).field().update(cx, |field, cx| {
            field.set_auto_grow(fewest_rows, MOST_ROWS, cx);
        });
        let end = draft.len();
        self.composer_in_mut(pane)
            .input
            .load(draft, end..end, lists::content, window, cx);
        self.follow_draft(pane, window, cx);
    }

    pub fn follow_draft(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        let Some(of) = draft_of(self.at_in(pane)) else {
            return;
        };
        let hub = self.hub.clone();
        let input = &mut self.composer_in_mut(pane).input;
        if input.sync_from_draft(&of, &hub, lists::content, window, cx) {
            cx.notify();
        }
        let files = self.hub.read(cx).drafts().attached(&of).to_vec();
        let cards = &mut self.composer_in_mut(pane).cards;
        cards.retain(|id, _| files.iter().any(|file| file.id == *id));
        for file in files {
            if self.composer_in(pane).cards.contains_key(&file.id) {
                continue;
            }
            let id = file.id;
            self.composer_in_mut(pane).cards.insert(id, None);
            let drawn = cx.background_spawn(async move { card(&file) });
            cx.spawn(async move |shell, cx| {
                let drawn = drawn.await;
                let _ = shell.update(cx, |shell, cx| {
                    if let Some(card) = shell.composer_in_mut(pane).cards.get_mut(&id) {
                        *card = Some(drawn);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn attached<'a>(&self, pane: Pane, cx: &'a App) -> &'a [Attached] {
        let of = draft_of(self.at_in(pane));
        of.map_or(&[], |of| self.hub.read(cx).drafts().attached(&of))
    }

    pub(crate) fn remember_project(&self, target: ThreadTarget, cx: &mut Context<Self>) {
        let Some(id) = meh_client::id_across_versions(target) else {
            return;
        };
        self.hub.update(cx, |hub, cx| {
            hub.remember(cx, |prefs| prefs.last_project = Some(id));
        });
    }

    pub fn change_project(
        &mut self,
        target: ThreadTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.read(cx);
        let last = hub.prefs.last_place_of(target);
        let start = self.composer.start.for_project(&hub.index, target, last);
        self.at = At::New(Some(target));
        self.composer.added = None;
        self.start_with(|its| *its = start, window, cx);
        self.remember_project(target, cx);
        self.side_opened(window, cx);
        self.tell_pages_whats_around(cx);
        self.focus_main(window, cx);
        cx.notify();
    }

    pub fn start_on_if_it_can(&mut self, on: Where, window: &mut Window, cx: &mut Context<Self>) {
        let mut start = self.composer.start.clone();
        start.pick_place(on);
        if let At::New(Some(target)) = self.at {
            let hub = self.hub.read(cx);
            let last = hub.prefs.last_place_of(target);
            start = start.for_project(&hub.index, target, last);
        }
        self.start_with(|its| *its = start, window, cx);
    }

    pub fn start_with(
        &mut self,
        change: impl FnOnce(&mut Start),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        change(&mut self.composer.start);
        self.offer_skills(Pane::Main, window, cx);
        cx.notify();
    }

    pub fn pick_profile(
        &mut self,
        profile: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.added = None;
        if let Some(space) = self.space_to_start(Pane::Main, cx) {
            return self.change_space_start(space, |start| start.pick_profile(profile), cx);
        }
        self.start_with(|start| start.pick_profile(profile), window, cx);
        let state = &self.hub.read(cx).index.state;
        let its_chats = match self.at {
            At::New(Some(ThreadTarget::Chat(_))) => state.chat_of(profile),
            _ => None,
        };
        let its_chats = its_chats.map(ThreadTarget::from);
        if let Some(chat) = its_chats.filter(|chat| self.at != At::New(Some(*chat))) {
            self.change_project(chat, window, cx);
        }
    }

    pub fn space_to_start(&self, pane: Pane, cx: &App) -> Option<SpaceId> {
        let hub = self.hub.read(cx);
        let start = self
            .at_in(pane)
            .thread()
            .and_then(|it| hub.board.space_start(it));
        start.map(|(space, _)| space)
    }

    pub fn change_space_start(
        &mut self,
        space: SpaceId,
        change: impl FnOnce(&mut Start),
        cx: &mut Context<Self>,
    ) {
        self.hub.update(cx, |hub, cx| {
            hub.board.change_space_start(space, change);
            cx.notify();
        });
    }

    pub fn starts_with_added(
        &mut self,
        profile: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if has_a_model_on(&self.hub.read(cx).index.state, profile) {
            self.composer.added = Some(profile);
            self.complete_start(window, cx);
        }
    }

    pub fn complete_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let added = self
            .composer
            .added
            .filter(|_| matches!(self.at, At::New(_)));
        let index = &self.hub.read(cx).index;
        if let Some(id) = added.and_then(|id| could_start_with(index, id)) {
            self.pick_profile(id, window, cx);
        }
        let At::New(Some(target)) = self.at else {
            return;
        };
        let hub = self.hub.read(cx);
        let last = hub.prefs.last_place_of(target);
        let mut start = self.composer.start.clone();
        if start.complete(&hub.index, target, last) {
            self.start_with(|its| *its = start, window, cx);
        }
    }

    pub fn worker(&self, cx: &App) -> Option<DeviceId> {
        match self.at {
            At::Thread(thread) => self
                .hub
                .read(cx)
                .index
                .threads
                .get(&thread)
                .map(|listed| listed.worker),
            At::New(Some(project)) => self
                .composer
                .start
                .worker(&self.hub.read(cx).index, project),
            _ => None,
        }
    }

    pub fn profile(&self, pane: Pane, cx: &App) -> Option<ProfileId> {
        match self.at_in(pane) {
            At::Thread(thread) => self
                .hub
                .read(cx)
                .index
                .threads
                .get(&thread)
                .map(|listed| listed.summary.profile),
            At::New(_) => self.composer_in(pane).start.profile,
            _ => None,
        }
    }

    pub fn choice(&self, pane: Pane, cx: &App) -> Option<ModelChoice> {
        let hub = self.hub.read(cx);
        match self.at_in(pane) {
            At::Thread(thread) => hub
                .index
                .threads
                .get(&thread)
                .map(|listed| listed.summary.choice.clone()),
            At::New(Some(project)) => self.composer_in(pane).start.choice(&hub.index, project),
            _ => None,
        }
    }

    fn column(&self, pane: Pane) -> Column {
        Column::within(self.composer_in(pane).room.get().into())
    }

    fn column_to_level_with(&self, pane: Pane) -> Column {
        match self.beside.thread {
            Some(_) => {
                let rooms = [Pane::Main, Pane::Split].map(|pane| self.composer_in(pane).room.get());
                Column::within(rooms[0].max(rooms[1]).into())
            }
            None => self.column(pane),
        }
    }

    fn running(&self, pane: Pane, cx: &App) -> Option<ThreadId> {
        let At::Thread(thread) = self.at_in(pane) else {
            return None;
        };
        let listed = self.hub.read(cx).index.threads.get(&thread)?;
        listed.status.can_stop.then_some(thread)
    }

    pub(crate) fn is_composer_empty(&self, pane: Pane, cx: &App) -> bool {
        self.composer_in(pane).value(cx).trim().is_empty() && self.attached(pane, cx).is_empty()
    }

    pub fn stoppable_by_key(&self, window: &Window, cx: &App) -> Option<ThreadId> {
        let is_typing = window
            .context_stack()
            .iter()
            .any(|context| context.contains("Input"));
        let pane = self.composing();
        let here = self.composer_in(pane).is_focused(window, cx);
        let showing_chat = pane == Pane::Split || !self.is_conversation_covered(window);
        self.running(pane, cx)
            .filter(|_| showing_chat && self.is_composer_empty(pane, cx) && (here || !is_typing))
    }

    pub fn stop(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        self.tell(StopThread { thread }, cx);
    }

    fn has_a_queue(&self, pane: Pane, cx: &App) -> bool {
        let page = self.page_in(pane);
        matches!(self.at_in(pane), At::Thread(_))
            && page.is_some_and(|page| page.read(cx).has_a_queue())
    }

    pub fn why_unavailable(&self, pane: Pane, cx: &App) -> Option<String> {
        let thread = self.at_in(pane).thread()?;
        spaces::unavailable(&self.hub.read(cx).index, thread)
    }

    pub fn expired(&self, pane: Pane, cx: &App) -> Option<ThreadId> {
        let At::Thread(thread) = self.at_in(pane) else {
            return None;
        };
        let listed = self.hub.read(cx).index.threads.get(&thread)?;
        listed.summary.has_expired().then_some(thread)
    }

    fn explicit_reply_to(&self, pane: Pane, cx: &App) -> Option<meh_proto::event::ReplyTo> {
        let of = draft_of(self.at_in(pane))?;
        self.hub.read(cx).drafts().reply_to(&of).cloned()
    }

    fn raw_ambient_reply(
        &self,
        pane: Pane,
        window: &Window,
        cx: &App,
    ) -> Option<(ThreadId, meh_client::tabs::Key, meh_proto::event::ReplyTo)> {
        let At::Thread(thread) = self.at_in(pane) else {
            return None;
        };
        if !self.is_conversation_covered(window) {
            return None;
        }
        let id = self.active_card_id(window)?;
        if id.thread != Some(thread) {
            return None;
        }
        let reply = self.cards.get(&id)?.ambient_reply(cx)?;
        Some((thread, id.key, reply))
    }

    pub(crate) fn is_ambient_suppressed(
        &self,
        thread: ThreadId,
        target: &meh_proto::event::ReplyTarget,
    ) -> bool {
        self.suppressed_ambient
            .contains_key(&(thread, ambient_suppression_key(target)))
    }

    pub(crate) fn suppress_ambient(
        &mut self,
        thread: ThreadId,
        key: AmbientSuppressionKey,
        tab: Option<meh_client::tabs::Key>,
    ) -> bool {
        self.suppressed_ambient.insert((thread, key), tab).is_none()
    }

    fn active_ambient_reply(
        &self,
        pane: Pane,
        window: &Window,
        cx: &App,
    ) -> Option<meh_proto::event::ReplyTo> {
        let (thread, _, reply) = self.raw_ambient_reply(pane, window, cx)?;
        if self.is_ambient_suppressed(thread, &reply.to) {
            return None;
        }
        Some(reply)
    }

    pub(crate) fn clear_suppressed_ambient_for_tab(
        &mut self,
        thread: ThreadId,
        tab_key: &meh_client::tabs::Key,
        cx: &App,
    ) {
        if let Some(card) = self
            .cards
            .get(&meh_client::cards::CardId::new(thread, tab_key.clone()))
            && let Some(ambient) = card.ambient_reply(cx)
        {
            self.suppressed_ambient
                .remove(&(thread, ambient_suppression_key(&ambient.to)));
        }
        self.suppressed_ambient.retain(|(entry_thread, target), owner| {
            if *entry_thread != thread {
                return true;
            }
            if owner
                .as_ref()
                .is_some_and(|key| meh_client::tabs::is_same_key(key, tab_key))
            {
                return false;
            }
            match tab_key {
                meh_client::tabs::Key::Space(meh_client::tabs::SpacePanel::Files) => {
                    !matches!(target, AmbientSuppressionKey::File(path) if path.starts_with("files/"))
                }
                meh_client::tabs::Key::Space(meh_client::tabs::SpacePanel::Brief) => !matches!(
                    target,
                    AmbientSuppressionKey::File(path) if path == "BRIEF.md" || path == "AGENTS.md"
                ),
                meh_client::tabs::Key::Space(meh_client::tabs::SpacePanel::Memory) => !matches!(
                    target,
                    AmbientSuppressionKey::File(path) if path == meh_client::spaces::MEMORY_FILE
                ),
                _ => true,
            }
        });
    }

    fn reply_to(&self, pane: Pane, window: &Window, cx: &App) -> Option<meh_proto::event::ReplyTo> {
        let explicit = self.explicit_reply_to(pane, cx);
        let ambient = self.active_ambient_reply(pane, window, cx);
        meh_client::replies::effective_reply(explicit.as_ref(), ambient.as_ref())
    }

    pub fn clear_reply_to(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let pane = self.composing();
        let Some(of) = draft_of(self.at_in(pane)) else {
            return false;
        };
        if self.hub.read(cx).drafts().reply_to(&of).is_some() {
            if let Some((active_thread, tab_key, ambient)) =
                self.raw_ambient_reply(pane, window, cx)
            {
                self.suppress_ambient(
                    active_thread,
                    ambient_suppression_key(&ambient.to),
                    Some(tab_key),
                );
            }
            self.hub
                .update(cx, |hub, cx| hub.set_reply_to(&of, None, cx));
            return true;
        }
        if self.composer_in(pane).is_focused(window, cx)
            && self.hub.read(cx).drafts().artifact_origin(&of).is_none()
            && let Some((thread, tab_key, reply)) = self.raw_ambient_reply(pane, window, cx)
            && self.suppress_ambient(thread, ambient_suppression_key(&reply.to), Some(tab_key))
        {
            cx.notify();
            return true;
        }
        false
    }
}
