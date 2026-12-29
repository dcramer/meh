mod lists;
mod skills;

use crate::{
    keys, mascot_peek,
    middle_click::{MiddleClick as _, insert, point_at},
    overlays::{Kind, then},
    shell::{At, Shell},
    theme::{SLAB, look},
    ui::{self, Ring as _, Weight, sentence},
    ui_inspector::{self, Named as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{InputEvent, Textarea, TextareaState},
    *,
};
use meh_client::{
    agents::turning_on,
    attachments,
    client_state::FilledIn,
    column::Column,
    compose::{self, Start},
    drafts::{Attached, Of, Written},
    empty_states::{Moment, say},
    formatting, limits,
    outbox::why_cant_write_to,
    prompts,
    provider_keys::{could_start_with, has_a_model_on},
    sign_ins, spaces,
};
use meh_link::{
    api::{StartThread, profiles::Room, sign_ins::SignInTo},
    habitat::{self, Wanted},
    placement,
    shared::{PromptSource, Where},
};
use meh_proto::{
    event::ModelChoice,
    extension::ExtensionMetadata,
    goal,
    id::{DeviceId, FileId, MessageId, ProfileId, ProjectId, QuestionId, SpaceId, ThreadId},
    thread::ThreadTarget,
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const LONG_PASTE: usize = 2_000;
const MOST_ROWS: usize = 14;
const REPEAT_FOLLOWS_RELEASE_WITHIN: Duration = Duration::from_millis(40);
const FIRST_REPEAT_WITHIN: Duration = Duration::from_millis(1200);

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

#[derive(Clone)]
struct Card {
    label: String,
    picture: Option<Arc<Image>>,
}

pub struct Composer {
    pub field: Entity<TextareaState>,
    placeholder: String,
    cards: BTreeMap<FileId, Option<Card>>,
    shown: String,
    was_composing: bool,
    start: Start,
    added: Option<ProfileId>,
    untouched: Option<String>,
    skills: skills::Skills,
}

impl Composer {
    pub fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, MOST_ROWS)
                .submit_on_enter(true)
        });
        cx.subscribe_in(
            &field,
            window,
            |shell, field, event, window, cx| match event {
                InputEvent::Change => {
                    field.update(cx, lists::sync);
                    shell.composer_changed(cx);
                    shell.offer_skills(window, cx);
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
                        shell.send(window, cx);
                    }
                }
                _ => {}
            },
        )
        .detach();
        cx.observe_in(&field, window, |shell, field, window, cx| {
            let is_composing = field.read(cx).is_composing();
            let ended_composition =
                std::mem::replace(&mut shell.composer.was_composing, is_composing) && !is_composing;
            if ended_composition {
                shell.follow_draft(window, cx);
            }
            shell.follow_what_you_type(cx);
        })
        .detach();
        Self {
            field,
            placeholder: String::new(),
            cards: BTreeMap::new(),
            shown: String::new(),
            was_composing: false,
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
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }

    pub fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.field.focus_handle(cx).is_focused(window)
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
    pub fn composer_changed(&mut self, cx: &mut Context<Self>) {
        let field = self.composer.field.read(cx);
        let Some(of) = draft_of(self.at).filter(|_| !field.is_composing()) else {
            return;
        };
        let typed = field.value().to_string();
        let draft = self.hub.read(cx).drafts().text(&of);
        let text = compose::catches_up(draft, &self.composer.shown, &typed);
        let is_behind = text != typed;
        self.composer.shown = typed;
        if let Some(peek) = self.peek.as_ref().filter(|_| !text.is_empty()) {
            peek.update(cx, |peek, cx| peek.read_along(cx));
            self.tips.update(cx, |tips, cx| tips.stay(cx));
        }
        self.hub.update(cx, |hub, cx| {
            hub.types(&of, &text, cx);
            if is_behind {
                cx.notify();
            }
        });
        cx.notify();
    }

    pub fn fill_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(of) = draft_of(self.at) else {
            return;
        };
        let hub = self.hub.read(cx);
        let draft = hub.drafts().text(&of).to_owned();
        if let At::New(project) = self.at {
            self.composer.added = None;
            self.composer.start = project.map_or_else(Start::default, |target| {
                Start::usual(&hub.index, target, hub.prefs.last_place_of(target))
            });
        }
        let fewest_rows = if matches!(self.at, At::New(_)) { 3 } else { 1 };
        self.composer.field.update(cx, |field, cx| {
            field.set_auto_grow(fewest_rows, MOST_ROWS, cx);
            let end = draft.len();
            field.set_value(lists::content(draft.clone()), window, cx);
            field.set_selected_range(end..end, cx);
        });
        self.composer.shown = draft;
        self.follow_draft(window, cx);
    }

    pub fn follow_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(of) = draft_of(self.at) else { return };
        let draft = self.hub.read(cx).drafts().text(&of).to_owned();
        let (is_composing, typed) = {
            let field = self.composer.field.read(cx);
            (field.is_composing(), field.value().to_string())
        };
        if draft != self.composer.shown && !is_composing {
            let text = if typed != self.composer.shown {
                let merged = compose::catches_up(&draft, &self.composer.shown, &typed);
                if merged != draft {
                    self.hub.update(cx, |hub, cx| hub.types(&of, &merged, cx));
                }
                merged
            } else {
                draft
            };
            self.composer.shown.clone_from(&text);
            if text != typed {
                self.turns_to(text, window, cx);
            }
            cx.notify();
        }
        let files = self.hub.read(cx).drafts().attached(&of).to_vec();
        let cards = &mut self.composer.cards;
        cards.retain(|id, _| files.iter().any(|file| file.id == *id));
        for file in files {
            if self.composer.cards.contains_key(&file.id) {
                continue;
            }
            let id = file.id;
            self.composer.cards.insert(id, None);
            let drawn = cx.background_spawn(async move { card(&file) });
            cx.spawn(async move |shell, cx| {
                let drawn = drawn.await;
                let _ = shell.update(cx, |shell, cx| {
                    if let Some(card) = shell.composer.cards.get_mut(&id) {
                        *card = Some(drawn);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn attached<'a>(&self, cx: &'a App) -> &'a [Attached] {
        let of = draft_of(self.at);
        of.map_or(&[], |of| self.hub.read(cx).drafts().attached(&of))
    }

    fn remember_project(&self, target: ThreadTarget, cx: &mut Context<Self>) {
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
        self.offer_skills(window, cx);
        cx.notify();
    }

    pub fn pick_profile(
        &mut self,
        profile: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.added = None;
        if let Some(space) = self.space_to_start(cx) {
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

    pub fn space_to_start(&self, cx: &App) -> Option<SpaceId> {
        let hub = self.hub.read(cx);
        let start = self.at.thread().and_then(|it| hub.board.space_start(it));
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

    fn update_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let listed = match self.at {
            At::Thread(thread) => index.threads.get(&thread),
            _ => None,
        };
        let words = match listed {
            Some(_) if self.space_to_start(cx).is_some() => "What should we work on?".to_owned(),
            None => "What should we work on?".to_owned(),
            Some(its)
                if its.status.your_message_goes_out_ms.is_none() && self.has_choice(1, cx) =>
            {
                "Or answer in your own words".to_owned()
            }
            Some(its) => compose::prompt(index, its),
        };
        let words = self.talks_here().map_or(words, str::to_owned);
        if self.composer.placeholder != words {
            self.composer.placeholder.clone_from(&words);
            self.composer.field.update(cx, |field, cx| {
                field.set_placeholder(words, window, cx);
            });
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

    pub fn profile(&self, cx: &App) -> Option<ProfileId> {
        match self.at {
            At::Thread(thread) => self
                .hub
                .read(cx)
                .index
                .threads
                .get(&thread)
                .map(|listed| listed.summary.profile),
            At::New(_) => self.composer.start.profile,
            _ => None,
        }
    }

    pub fn choice(&self, cx: &App) -> Option<ModelChoice> {
        let hub = self.hub.read(cx);
        match self.at {
            At::Thread(thread) => hub
                .index
                .threads
                .get(&thread)
                .map(|listed| listed.summary.choice.clone()),
            At::New(Some(project)) => self.composer.start.choice(&hub.index, project),
            _ => None,
        }
    }

    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.talks_here().is_some() {
            return self.stop_talking(cx);
        }
        if self.composer.field.read(cx).is_composing() {
            return;
        }
        let of = draft_of(self.at);
        if let Some(of) = &of {
            let generation = self.hub.read(cx).draft_generation(of);
            if self.speech(cx).read(cx).is_talking_in(of, generation) {
                return self.cant("Still turning speech into text in another window.", cx);
            }
            if self.hub.read(cx).is_arriving(of) {
                return self.cant("Still attaching a file. Give it a second.", cx);
            }
            let typed = self.composer.field.read(cx).value().to_string();
            let draft = self.hub.read(cx).drafts().text(of);
            if draft != self.composer.shown && draft != typed {
                self.follow_draft(window, cx);
                return;
            }
            if typed != self.composer.shown {
                if draft == typed {
                    self.composer.shown = typed;
                } else {
                    self.composer_changed(cx);
                }
            }
        }
        let text = self.composer.field.read(cx).value().trim().to_owned();
        if text.is_empty() && self.attached(cx).is_empty() {
            return;
        }
        match self.at {
            At::Thread(thread) => self.reply(thread, text, window, cx),
            At::New(Some(project)) => self.start_thread(project, text, window, cx),
            At::New(None) => self.open_picker(Kind::Projects, window, cx),
            _ => {}
        }
    }

    fn reply(
        &mut self,
        thread: ThreadId,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.read(cx);
        let Some(listed) = hub.index.threads.get(&thread) else {
            return;
        };
        let is_goal = goal::is_command(&text) || self.names_a_command(&text);
        let asks = listed.summary.question.is_some();
        let is_answer = asks
            && !is_goal
            && self.attached(cx).is_empty()
            && self.explicit_reply_to(cx).is_none();
        let target = listed.target;
        if is_answer {
            let replied = self.page.update(cx, |page, cx| {
                page.with_board(cx, |conversation, board| conversation.reply(board, &text))
            });
            if let Err(why) = replied {
                return self.cant(why, cx);
            }
            return self.remember_project(target, cx);
        }
        if !self.can_write_to(thread, window, cx) {
            return;
        }
        let written = match self.written(&Of::Thread(thread), &text, window, cx) {
            Ok(written) => written,
            Err(why) => return self.cant(sentence(&why), cx),
        };
        self.say_to(thread, written, cx);
        self.remember_project(target, cx);
        self.composer.focus(window, cx);
        self.follow_draft(window, cx);
    }

    pub fn says_from_a_screen(
        &mut self,
        thread: ThreadId,
        things: &[String],
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.can_write_to(thread, window, cx) {
            return false;
        }
        let written = self.hub.read(cx).board.drafts().noted(thread, things, text);
        self.say_to(thread, written, cx).is_some()
    }

    fn can_write_to(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let hub = self.hub.read(cx);
        let Some(listed) = hub.index.threads.get(&thread) else {
            return false;
        };
        let waits_on_the_gateway = hub.index.starting.contains_key(&thread);
        let nobody_there = || {
            let (space, start) = hub.board.space_start(thread)?;
            let now = meh_client::now_ms();
            let is_nobody = start.profile.is_none();
            is_nobody.then(|| compose::space::notice(&hub.index, space, &start, now))?
        };
        if let Some(why) = why_cant_write_to(&hub.index, thread).or_else(nobody_there) {
            self.cant(sentence(&why), cx);
            return false;
        }
        let (worker, profile) = (listed.worker, listed.summary.profile);
        if let Some(why) = placement::why_off(&hub.index, Some(worker), profile) {
            let Some(undo) = turning_on(&hub.index, profile) else {
                self.cant(why, cx);
                return false;
            };
            self.confirm(
                why,
                "Your message is still here.",
                undo.words,
                then(move |shell, _, cx| shell.change(undo.change.clone(), cx)),
                window,
                cx,
            );
            return false;
        }
        let kind = hub.index.lives_in(thread).unwrap_or_default();
        if !waits_on_the_gateway && !habitat::is_signed_in_on(&hub.index, kind, worker, profile) {
            if let Err(why) = habitat::suits_device(&hub.index, kind, worker) {
                self.cant(sentence(&why), cx);
                return false;
            }
            let shared = match hub.index.state.profile(profile) {
                Ok(shared) => shared,
                Err(why) => {
                    self.cant(sentence(why), cx);
                    return false;
                }
            };
            if !shared.account.is_signed_in_on_each_device() {
                let place = if shared.account.is_shared() {
                    "Your gateway".to_owned()
                } else {
                    hub.device_name(worker)
                };
                let (title, why) = if sign_ins::has_key(&shared.account) {
                    let to = SignInTo::Profile { profile, on: None };
                    let title = sign_ins::not_signed_in(&hub.index, to);
                    (title, "Your message is still here.".to_owned())
                } else {
                    let why = format!("{place} got signed out. Your message is still here.");
                    (format!("Sign in to {}?", shared.name), why)
                };
                self.confirm(
                    title,
                    why,
                    sign_ins::button(&shared.account),
                    then(move |shell, window, cx| shell.sign_in_to(profile, window, cx)),
                    window,
                    cx,
                );
                return false;
            }
        }
        self.link(cx).is_some()
    }

    fn written(&self, of: &Of, text: &str, window: &Window, cx: &App) -> Result<Written, String> {
        let drafts = self.hub.read(cx).drafts();
        let files: Vec<_> = drafts.attached(of).iter().map(|file| file.id).collect();
        let mut written = drafts.written(of, text, &files)?;
        if written.reply_to.is_none() && matches!(of, Of::Thread(_)) && !self.names_a_command(text)
        {
            written.reply_to = self.active_ambient_reply(window, cx);
        }
        Ok(written)
    }

    pub fn say_to(
        &self,
        thread: ThreadId,
        written: Written,
        cx: &mut Context<Self>,
    ) -> Option<MessageId> {
        let on_tab = self.has_active_tab();
        self.page.update(cx, |page, cx| {
            page.with_board(cx, |conversation, board| {
                if on_tab {
                    conversation.write_without_scrolling(board, thread, written)
                } else {
                    conversation.write(board, thread, written)
                }
            })
        })
    }

    fn number_typed(&self, cx: &App) -> Option<usize> {
        if !self.attached(cx).is_empty() || self.explicit_reply_to(cx).is_some() {
            return None;
        }
        let value = self.composer.field.read(cx).value();
        let typed = Some(value.trim()).filter(|text| text.len() == 1)?;
        let number = typed.parse().ok()?;
        self.has_choice(number, cx).then_some(number)
    }

    fn question(&self, cx: &App) -> Option<QuestionId> {
        let At::Thread(thread) = self.at else {
            return None;
        };
        let page = self.page.read(cx);
        let listed = self.hub.read(cx).index.threads.get(&thread)?;
        listed.summary.question.filter(|_| page.is_shown())
    }

    fn has_choice(&self, number: usize, cx: &App) -> bool {
        self.question(cx)
            .is_some_and(|question| self.page.read(cx).choice(question, number).is_some())
    }

    fn start_thread(
        &mut self,
        target: ThreadTarget,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.composer.start.profile else {
            if self.is_getting_agents_ready(cx) {
                let words = "Still getting your agents ready. Give it a second.";
                return self.cant(words, cx);
            }
            return self.add_profile(window, cx);
        };
        let Some(choice) = self.choice(cx) else {
            return;
        };
        let Some(on) = self.composer.start.on.clone() else {
            return self.cant("Choose a device to run this on.", cx);
        };
        let index = &self.hub.read(cx).index;
        let wanted = (target, Wanted::AS_PICKED);
        let signs_in_on = compose::signs_in_on(index, wanted, profile, &choice.model, &on);
        let signs_in_on = match signs_in_on {
            Ok(signs_in_on) => signs_in_on,
            Err(why) => return self.cant(why, cx),
        };
        let written = match self.written(&Of::New, &text, window, cx) {
            Ok(written) => written,
            Err(why) => return self.cant(sentence(&why), cx),
        };
        let last = on.clone();
        let prompt_source = {
            let hub = self.hub.read(cx);
            (!target.is_chat())
                .then(|| hub.drafts().prompt_source(&Of::New).cloned())
                .flatten()
        };
        let start = StartThread {
            id: ThreadId::made_at(meh_client::now_ms()),
            on,
            target,
            profile,
            choice,
            content: vec![],
            parent: None,
            sender: None,
            title: None,
            notes: ExtensionMetadata::new(),
            message: None,
            may_wait: false,
            habitat: None,
            prompt_source,
        };
        self.hub.update(cx, |hub, cx| {
            hub.remember(cx, |prefs| {
                prefs.remember_place(target, last);
            });
        });
        self.launch(start, written, signs_in_on, window, cx);
    }

    fn launch(
        &mut self,
        start: StartThread,
        written: Written,
        signs_in_on: Option<DeviceId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.link(cx).is_none() {
            return;
        }
        let (id, profile) = (start.id, start.profile);
        self.page.update(cx, |page, cx| {
            page.with_board(cx, |conversation, board| {
                conversation.start(board, start, written);
            });
        });
        self.go(At::Thread(id), window, cx);
        if let Some(device) = signs_in_on {
            self.sign_in_on(device, profile, window, cx);
        }
    }

    pub fn open_prompt(
        &mut self,
        text: String,
        target: Option<ThreadTarget>,
        source: Option<PromptSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.prompt_enter_guard.arm(Instant::now());
        if self.over.is_some() {
            self.dismiss(window, cx);
        }
        self.hub
            .update(cx, |hub, cx| hub.replace_prompt(&text, source, cx));
        self.cancel_talk_for(&Of::New, cx);
        self.composer.untouched = None;
        self.go(At::New(target), window, cx);
        if !matches!(self.at, At::New(_)) {
            return;
        }
        self.composer.shown.clone_from(&text);
        self.composer.field.update(cx, |field, cx| {
            field.set_value(lists::content(text), window, cx);
            field.set_selected_range(0..0, cx);
        });
        self.composer.focus(window, cx);
        self.follow_draft(window, cx);
    }

    pub fn begin_thread(
        &mut self,
        project: ProjectId,
        words: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.over.is_some() {
            self.dismiss(window, cx);
        }
        self.hub
            .update(cx, |hub, cx| hub.clear_prompt_source(&Of::New, cx));
        let at = At::New(Some(project.into()));
        self.go(at, window, cx);
        if self.at != at {
            return;
        }
        let typed = self.composer.field.read(cx).value();
        let text = prompts::put_in(&typed, self.composer.untouched.as_deref(), words);
        self.composer.untouched = (text == words).then(|| words.to_owned());
        self.write_on(text, window, cx);
    }

    pub(crate) fn append_to_composer(
        &mut self,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typed = self.composer.field.read(cx).value();
        let next = crate::tab_drag::append_to_draft(&typed, name);
        self.write_on(next, window, cx);
    }

    fn turns_to(&self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.field.update(cx, |field, cx| {
            let (selected, before) = (field.selected_range(), field.value());
            let added = match text.ends_with(&*before) {
                true => text.len() - before.len(),
                false => 0,
            };
            let start = text.floor_char_boundary(selected.start + added);
            let end = text.floor_char_boundary(selected.end + added);
            field.set_value(lists::content(text), window, cx);
            field.set_selected_range(start..end, cx);
        });
    }

    fn attach<R>(&self, reads: Vec<R>, cx: &mut Context<Self>)
    where
        R: FnOnce() -> Result<(String, Vec<u8>), String> + Send + 'static,
    {
        if let Some(of) = draft_of(self.at) {
            self.hub.update(cx, |hub, cx| hub.attach(of, reads, cx));
        }
    }

    fn attach_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let reads = paths.into_iter().map(|path| move || read_file(&path));
        self.attach(reads.collect(), cx);
    }

    fn pasted(&mut self, item: &ClipboardItem, cx: &mut Context<Self>) -> bool {
        let mut taken = false;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    let name = format!("image.{}", image.format.extension());
                    let bytes = image.bytes.clone();
                    self.attach(vec![move || Ok((name, bytes))], cx);
                    taken = true;
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    self.attach_files(paths.paths().to_vec(), cx);
                    taken = true;
                }
                ClipboardEntry::String(_) => {}
            }
        }
        let text = item
            .text()
            .filter(|text| !taken && text.chars().nth(LONG_PASTE).is_some());
        if let Some(text) = text {
            self.attach(
                vec![move || Ok((attachments::PASTED.into(), text.into_bytes()))],
                cx,
            );
            taken = true;
        }
        cx.notify();
        taken
    }

    pub fn say_below(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = compose::below(&self.composer.field.read(cx).value(), words);
        self.write_on(text, window, cx);
    }

    pub fn set_goal(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_conversation(thread, window, cx);
        let text = goal::to_command(&self.composer.field.read(cx).value());
        self.write_on(text, window, cx);
    }

    fn write_on(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.field.update(cx, |field, cx| {
            let end = text.len();
            field.set_value(lists::content(text), window, cx);
            field.set_selected_range(end..end, cx);
        });
        self.composer.focus(window, cx);
        self.composer_changed(cx);
    }

    pub fn attach_picture(
        &mut self,
        picture: &gpui_kit::Image,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = format!("screen.{}", picture.format.extension());
        let bytes = picture.bytes.clone();
        self.attach(vec![|| Ok((name, bytes))], cx);
        self.composer.focus(window, cx);
        cx.notify();
    }

    fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(of) = draft_of(self.at) else {
            return;
        };
        let generation = self.hub.read(cx).draft_generation(&of);
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        };
        let asked = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |shell, cx| {
            if let Ok(Ok(Some(paths))) = asked.await {
                let _ = shell.update(cx, |shell, cx| {
                    let reads = paths
                        .into_iter()
                        .map(|path| move || read_file(&path))
                        .collect();
                    let is_same = draft_of(shell.at).as_ref() == Some(&of)
                        && shell.hub.read(cx).draft_generation(&of) == generation;
                    if is_same {
                        shell.hub.update(cx, |hub, cx| hub.attach(of, reads, cx));
                    } else {
                        shell.cant("You left that draft before choosing those files.", cx);
                    }
                });
            }
        })
        .detach();
    }

    fn column(&self) -> Column {
        Column::within(self.room.get().into())
    }

    fn running(&self, cx: &App) -> Option<ThreadId> {
        let At::Thread(thread) = self.at else {
            return None;
        };
        let listed = self.hub.read(cx).index.threads.get(&thread)?;
        listed.status.can_stop.then_some(thread)
    }

    fn is_composer_empty(&self, cx: &App) -> bool {
        self.composer.field.read(cx).value().trim().is_empty() && self.attached(cx).is_empty()
    }

    pub fn stoppable_by_key(&self, window: &Window, cx: &App) -> Option<ThreadId> {
        let is_typing = window
            .context_stack()
            .iter()
            .any(|context| context.contains("Input"));
        let here = self.composer.is_focused(window, cx);
        let showing_chat = !self.is_side_alone(window);
        self.running(cx)
            .filter(|_| showing_chat && self.is_composer_empty(cx) && (here || !is_typing))
    }

    fn sends_when_stopped(&self, cx: &App) -> bool {
        matches!(self.at, At::Thread(_)) && self.page.read(cx).sends_when_stopped()
    }

    pub fn stop(&mut self, thread: ThreadId, cx: &mut Context<Self>) {
        if let Some(stops) = self.page.read(cx).stops(thread) {
            self.tell(stops, cx);
        }
    }

    fn has_a_queue(&self, cx: &App) -> bool {
        matches!(self.at, At::Thread(_)) && self.page.read(cx).has_a_queue()
    }

    fn render_stop(&self, thread: ThreadId, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let tip = if self.sends_when_stopped(cx) {
            "Send what's waiting now. Or press Esc twice"
        } else {
            "Stop. Or press Esc twice"
        };
        div()
            .id("stop")
            .role(Role::Button)
            .named("Stop")
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(28.))
            .rounded(px(6.))
            .bg(look.text)
            .ring_outside(&look)
            .cursor_pointer()
            .tooltip(ui::tip(tip, &self.holes))
            .child(ui::stop_mark(look.ink))
            .on_click(cx.listener(move |shell, click: &ClickEvent, window, cx| {
                shell.composer.focus(window, cx);
                let is_the_rest_of_a_double_click_on_send = click.click_count() > 1;
                if !is_the_rest_of_a_double_click_on_send {
                    shell.stop(thread, cx);
                }
            }))
            .into_any_element()
    }

    pub fn render_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(thread) = self.expired(cx) {
            return self.render_goes_on(thread, cx);
        }
        if self.why_unavailable(cx).is_some() {
            return Empty.into_any_element();
        }
        let look = look(cx);
        self.update_placeholder(window, cx);
        let running = self.running(cx);
        let empty = self.is_composer_empty(cx);
        let asks_to_stop = running.is_some_and(|thread| self.escape.asks_to_stop(thread)) && empty;
        if !asks_to_stop {
            self.escape.forget_to_ask();
        }
        let hub = self.hub.read(cx);
        let is_missing_a_choice = match self.at {
            At::New(project) => project.is_none() || self.profile(cx).is_none(),
            At::Thread(thread) => {
                let start = hub.board.space_start(thread);
                start.is_some_and(|(_, start)| start.profile.is_none())
            }
            _ => false,
        };
        let looks_off = empty || is_missing_a_choice;
        let shell = cx.weak_entity();
        let field = Textarea::new(&self.composer.field)
            .text_size(px(15.))
            .appearance(false)
            .bordered(false)
            .aria_label("Message")
            .token(lists::render)
            .on_paste(move |item, _, cx| {
                shell
                    .update(cx, |shell, cx| shell.pasted(item, cx))
                    .unwrap_or(false)
            });
        let now = meh_client::now_ms();
        let left = self.room_left(cx);
        let others = matches!(self.at, At::New(Some(project))
            if compose::another_has_room(&hub.index, project, &self.composer.start, now));
        let offers = others && left.as_ref().is_some_and(|(_, room)| room.is_out());
        let start = &self.composer.start;
        let notice = match self.at {
            At::New(project) => project
                .and_then(|project| compose::notice(&hub.index, project, start, now))
                .or_else(|| self.why_no_agent_is_ready(cx)),
            At::Thread(thread) if hub.board.space_start(thread).is_some() => hub
                .board
                .space_start(thread)
                .and_then(|(space, start)| compose::space::notice(&hub.index, space, &start, now))
                .or_else(|| self.why_no_agent_is_ready(cx)),
            _ => left
                .as_ref()
                .and_then(|(name, room)| limits::thread_notice(name, room, now)),
        };
        let on_tab = self.has_active_tab();
        let column = self.column();
        let bleed = px(column.bleed);
        let margin = px(column.beside_ground());
        let widest = px(column.widest_ground());
        self.can_join = notice.is_none();
        let joined = self.can_join && self.has_a_queue(cx);
        let number = self.number_typed(cx);
        self.page.update(cx, |page, _| page.set_number(number));
        let send_at = match left {
            Some((_, Room::Out { until_ms })) => Some(until_ms),
            _ => None,
        };
        let send = div()
            .id("send")
            .role(Role::Button)
            .named("Send")
            .tab_index(0)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(28.))
            .rounded(px(6.))
            .bg(if looks_off { look.raise_3 } else { look.text })
            .ring_outside(&look)
            .when(!empty, |button| button.cursor_pointer())
            .children(ui_inspector::off(empty))
            .tooltip(ui::tip(
                format!("Send. {} for a new line", keys::shown(keys::NEW_LINE)),
                &self.holes,
            ))
            .when_some(send_at, |button, until| {
                button
                    .w_auto()
                    .px(px(10.))
                    .text_size(ui::CONTROL)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if looks_off { look.faint } else { look.ink })
                    .child(format!("Send at {}", formatting::when(until, now)))
            })
            .when(send_at.is_none(), |button| {
                button.child(ui::icon("arrow-up").text_color(if looks_off {
                    look.faint
                } else {
                    look.ink
                }))
            })
            .on_click(cx.listener(|shell, _, window, cx| shell.send(window, cx)));
        let attach = ui::icon_button("attach", "paperclip", "Attach files", &self.holes, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.choose_files(window, cx)));
        let (beside, main) = match running {
            Some(thread) if empty => {
                let asks = asks_to_stop.then(|| {
                    let what = match self.sends_when_stopped(cx) {
                        true => "Esc again to send now",
                        false => "Esc again to stop",
                    };
                    div().flex_none().px(px(6.)).child(what).into_any_element()
                });
                (asks, self.render_stop(thread, cx))
            }
            Some(thread) => {
                let stop = ui::button("stop-beside", "Stop", Weight::Quiet, cx)
                    .text_color(look.quiet)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.stop(thread, cx)))
                    .into_any_element();
                (Some(stop), send.into_any_element())
            }
            None => (None, send.into_any_element()),
        };
        let shell = cx.weak_entity();
        let pastes = move |selected: ClipboardItem, at, window: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |shell, cx| {
                let field = shell.composer.field.clone();
                field.update(cx, |field, cx| point_at(field, at, window, cx));
                if !shell.pasted(&selected, cx) {
                    field.update(cx, |field, cx| insert(field, &selected, window, cx));
                }
            });
        };
        let place = self.chips.clone();
        let chips = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                if place.replace(bounds).size.width != bounds.size.width {
                                    window.request_animation_frame();
                                }
                            },
                            |_, (), _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .children(self.render_chips(window, cx)),
            )
            .children(beside)
            .child(attach)
            .children(self.render_talk(cx))
            .child(main);
        let box_ = div()
            .id("composer")
            .when(self.is_offering_skills(), |box_| {
                box_.key_context("List Naming")
            })
            .flex()
            .flex_col()
            .gap(px(10.))
            .w_full()
            .max_w(widest)
            .relative()
            .rounded(px(12.))
            .when(joined, |box_| {
                box_.rounded_t(px(0.)).border_t_1().border_color(look.line)
            })
            .bg(look.raise)
            .when(
                self.tab_drag_target(cx) == Some(crate::tab_drag::DropTarget::Composer),
                |box_| box_.bg(look.raise_3),
            )
            .p(px(11.))
            .children(self.render_reply_to(window, cx))
            .children(self.render_attached(cx))
            .child(
                div()
                    .mx(bleed - px(21.))
                    .text_size(px(15.))
                    .line_height(px(23.))
                    .on_middle_click_paste(pastes)
                    .child(field)
                    .children(ui_inspector::spot("Message")),
            )
            .child(chips)
            .child(self.holes.record())
            .child(self.spots.record_borderless("composer".into()))
            .child({
                let bounds_cell = self.composer_bounds.clone();
                canvas(
                    move |bounds, _, _| bounds_cell.set(Some(bounds)),
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0()
            })
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(look.raise_3))
            .on_drop(cx.listener(|shell, paths: &ExternalPaths, _, cx| {
                shell.attach_files(paths.paths().to_vec(), cx);
            }));
        let notice = notice.map(|words| {
            div()
                .relative()
                .flex()
                .items_center()
                .gap(px(8.))
                .w_full()
                .max_w(widest)
                .px(px(12.))
                .py(px(6.))
                .bg(look.ink)
                .text_size(ui::CONTROL)
                .text_color(look.quiet)
                .child(div().min_w_0().child(words))
                .when(offers, |line| {
                    line.child(
                        ui::button("pick-another", "Pick another", Weight::Quiet, cx).on_click(
                            cx.listener(|shell, _, window, cx| {
                                shell.open_picker(Kind::Profiles, window, cx)
                            }),
                        ),
                    )
                })
                .child(self.holes.record())
        });
        let is_new = matches!(self.at, At::New(_));
        div()
            .flex()
            .flex_col()
            .items_center()
            .min_h_0()
            .when(!is_new, |area| area.flex_none())
            .w_full()
            .px(margin)
            .pb(margin)
            .when(is_new || !self.can_join || (on_tab && !joined), |area| {
                area.pt(px(8.))
            })
            .map(|area| {
                if is_new {
                    area.child(self.render_greeting(notice).max_w(widest).px(bleed))
                } else {
                    area.children(notice)
                }
            })
            .child(box_.flex_none())
            .into_any_element()
    }

    pub fn why_unavailable(&self, cx: &App) -> Option<String> {
        let thread = self.at.thread()?;
        spaces::unavailable(&self.hub.read(cx).index, thread)
    }

    pub fn expired(&self, cx: &App) -> Option<ThreadId> {
        let At::Thread(thread) = self.at else {
            return None;
        };
        let listed = self.hub.read(cx).index.threads.get(&thread)?;
        listed.summary.has_expired().then_some(thread)
    }

    fn render_goes_on(&self, thread: ThreadId, cx: &mut Context<Self>) -> AnyElement {
        let column = self.column();
        let goes_on = cx.listener(move |shell, _, window, cx| {
            shell.goes_on_after(thread, window, cx);
        });
        div()
            .flex()
            .justify_center()
            .px(px(column.beside_ground()))
            .pb(px(column.beside_ground()))
            .child(
                div()
                    .flex()
                    .w_full()
                    .max_w(px(column.widest_ground()))
                    .px(px(column.bleed))
                    .child(
                        ui::button("continue", "Continue in a new thread", Weight::Plain, cx)
                            .on_click(goes_on),
                    )
                    .child(self.holes.record()),
            )
            .into_any_element()
    }

    fn goes_on_after(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let filled = self.hub.update(cx, |hub, cx| hub.continues(thread, cx));
        let Some(FilledIn { target, start, .. }) = filled else {
            return;
        };
        self.hub
            .update(cx, |hub, cx| hub.clear_prompt_source(&Of::New, cx));
        self.go(At::New(Some(target)), window, cx);
        self.start_with(|its| *its = start, window, cx);
    }

    pub fn render_tip(&self) -> Div {
        let column = self.column();
        div()
            .flex()
            .justify_center()
            .px(px(column.beside_ground()))
            .child(
                div()
                    .w_full()
                    .max_w(px(column.widest_ground()))
                    .px(px(column.bleed))
                    .child(self.tips.clone()),
            )
    }

    fn render_greeting(&self, notice: Option<Div>) -> Div {
        let words_need = if notice.is_some() { 400. } else { 240. };
        let has_room_to_peek = self.room.get() >= px(mascot_peek::WIDTH + words_need);
        let peek = self.peek.clone().filter(|_| has_room_to_peek);
        div()
            .flex()
            .items_end()
            .gap(px(12.))
            .w_full()
            .min_h_0()
            .overflow_hidden()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .pb(px(16.))
                    .child(
                        div()
                            .font_family(SLAB)
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_size(px(32.))
                            .line_height(relative(1.15))
                            .child(say(Moment::NewThread, meh_client::now_ms())),
                    )
                    .children(notice.map(|notice| notice.px(px(0.)).py(px(0.)))),
            )
            .children(peek)
    }

    fn explicit_reply_to(&self, cx: &App) -> Option<meh_proto::event::ReplyTo> {
        let of = draft_of(self.at)?;
        self.hub.read(cx).drafts().reply_to(&of).cloned()
    }

    fn raw_ambient_reply(
        &self,
        _window: &Window,
        cx: &App,
    ) -> Option<(ThreadId, meh_proto::event::ReplyTo)> {
        let At::Thread(thread) = self.at else {
            return None;
        };
        if !self.is_on_main_tab() {
            return None;
        }
        let key = &self.side.tabs.main_current()?.key;
        let id = meh_client::cards::CardId::new(thread, key.clone());
        let reply = self.cards.get(&id)?.ambient_reply(cx)?;
        Some((thread, reply))
    }

    fn active_ambient_reply(&self, window: &Window, cx: &App) -> Option<meh_proto::event::ReplyTo> {
        let (thread, reply) = self.raw_ambient_reply(window, cx)?;
        if self
            .suppressed_ambient
            .contains(&(thread, reply.to.clone()))
        {
            return None;
        }
        Some(reply)
    }

    pub(crate) fn clear_suppressed_ambient_for(
        &mut self,
        thread: ThreadId,
        target: &meh_proto::event::ReplyTarget,
    ) {
        self.suppressed_ambient.remove(&(thread, target.clone()));
    }

    fn reply_to(&self, window: &Window, cx: &App) -> Option<meh_proto::event::ReplyTo> {
        let explicit = self.explicit_reply_to(cx);
        let ambient = self.active_ambient_reply(window, cx);
        meh_client::replies::effective_reply(explicit.as_ref(), ambient.as_ref())
    }

    pub fn clear_reply_to(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(of) = draft_of(self.at) else {
            return false;
        };
        if self.hub.read(cx).drafts().reply_to(&of).is_none() {
            return false;
        }
        self.hub
            .update(cx, |hub, cx| hub.set_reply_to(&of, None, cx));
        true
    }

    fn render_reply_to(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let At::Thread(thread) = self.at else {
            return None;
        };
        let reply = self.reply_to(window, cx)?;
        let look = look(cx);
        let shown = meh_client::replies::present(&reply);
        let destination = meh_client::replies::destination(&reply);
        let is_file = shown.icon.is_some();
        let is_open_only = reply.is_open_only;
        let snapshot_path = (!is_open_only)
            .then(|| {
                self.hub
                    .read(cx)
                    .drafts()
                    .reply_snapshot(&Of::Thread(thread))
                    .and_then(|file| file.path())
                    .map(std::path::Path::to_path_buf)
            })
            .flatten();
        let ambient_target = reply.to.clone();
        let clear_label = if is_open_only {
            "Dismiss file context"
        } else {
            "Cancel reply"
        };
        let clear = ui::icon_button("clear-reply", "x", clear_label, &self.holes, cx)
            .size(px(22.))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if is_open_only {
                    shell
                        .suppressed_ambient
                        .insert((thread, ambient_target.clone()));
                    cx.notify();
                } else {
                    if let Some((active_thread, ambient)) = shell.raw_ambient_reply(window, cx) {
                        shell.suppressed_ambient.insert((active_thread, ambient.to));
                    }
                    shell.hub.update(cx, |hub, cx| {
                        hub.set_reply_to(&Of::Thread(thread), None, cx)
                    });
                }
            }));
        let secondary_icon = if snapshot_path.is_none() {
            shown.icon
        } else {
            None
        };
        let jump = div()
            .id("reply-to-jump")
            .role(Role::Button)
            .named(if is_file {
                format!("Replying to {}", shown.title)
            } else {
                "Replying to".to_owned()
            })
            .tab_index(0)
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(6.))
            .when(shown.can_jump, |row| {
                row.cursor_pointer()
                    .rounded(px(6.))
                    .hover(|style| style.bg(look.raise_3))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.open_reply_destination(thread, destination.clone(), window, cx);
                    }))
            })
            .px(px(4.))
            .py(px(2.))
            .child(ui::icon("reply").size(px(14.)).text_color(look.faint))
            .when_some(snapshot_path, |row, path| {
                row.child(
                    img(path)
                        .size(px(20.))
                        .flex_none()
                        .rounded(px(4.))
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when_some(secondary_icon, |row, icon_name| {
                row.child(ui::icon(&icon_name).size(px(13.)).text_color(look.faint))
            })
            .child(
                div()
                    .flex_none()
                    .text_size(if is_file { px(13.) } else { px(12.) })
                    .text_color(if is_file { look.quiet } else { look.faint })
                    .child(shown.title),
            )
            .when_some(shown.detail, |row, detail| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(look.faint)
                        .child(format!("· {detail}")),
                )
            })
            .when(!shown.snippet.is_empty(), |row| {
                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(13.))
                        .text_color(look.quiet)
                        .child(shown.snippet),
                )
            });
        Some(
            div()
                .id("reply-strip")
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(6.))
                .py(px(4.))
                .rounded(px(8.))
                .bg(look.raise_2)
                .child(jump)
                .child(clear)
                .into_any_element(),
        )
    }

    fn render_attached(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let of = draft_of(self.at)?;
        let files = self.attached(cx).to_vec();
        if files.is_empty() {
            return None;
        }
        let look = look(cx);
        let cards =
            files.into_iter().enumerate().map(|(at, file)| {
                let card = self.composer.cards.get(&file.id).cloned().flatten();
                let (id, of) = (file.id, of.clone());
                let picture = card.as_ref().and_then(|card| card.picture.clone());
                let picture = match picture {
                    Some(picture) => Some(
                        img(picture)
                            .size(px(34.))
                            .rounded(px(5.))
                            .object_fit(ObjectFit::Cover)
                            .into_any_element(),
                    ),
                    None => attachments::picture(&file.name)
                        .map(|_| div().size(px(34.)).into_any_element()),
                };
                let label = card.map_or(file.name, |card| card.label);
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(42.))
                    .px(px(6.))
                    .rounded(px(8.))
                    .bg(look.raise_2)
                    .text_size(px(12.))
                    .child(picture.unwrap_or_else(|| {
                        ui::icon("file").text_color(look.quiet).into_any_element()
                    }))
                    .child(div().max_w(px(180.)).truncate().child(label))
                    .child(
                        ui::icon_button(("detach", at), "x", "Remove", &self.holes, cx)
                            .size(px(22.))
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                shell.hub.update(cx, |hub, cx| hub.detaches(&of, id, cx));
                            })),
                    )
            });
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .pb(px(4.))
                .children(cards)
                .into_any_element(),
        )
    }
}

fn read_file(path: &std::path::Path) -> Result<(String, Vec<u8>), String> {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let failed = |why: &dyn std::fmt::Display| attachments::failed(&name, &why.to_string());
    let about = std::fs::metadata(path).map_err(|error| failed(&error))?;
    if about.is_dir() {
        return Err(failed(&"it's a folder"));
    }
    attachments::fits(&name, about.len())?;
    let bytes = std::fs::read(path).map_err(|error| failed(&error))?;
    Ok((name, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn held_enter_stays_blocked_after_prompt_handoff_and_on_dialog() {
        let mut guard = PromptEnterGuard::default();
        let t0 = Instant::now();
        guard.arm(t0);
        assert!(guard.blocks_action(t0 + Duration::from_millis(50), true));
        assert!(guard.blocks_action(t0 + Duration::from_millis(450), true));
        assert!(guard.blocks_action(t0 + Duration::from_millis(900), true));
        assert!(guard.blocks_action(t0 + Duration::from_millis(1800), true));

        guard.release_enter(t0 + Duration::from_millis(1850));
        assert!(guard.blocks_action(t0 + Duration::from_millis(1860), true));
        guard.release_enter(t0 + Duration::from_millis(1900));
        assert!(!guard.blocks_action(t0 + Duration::from_millis(1960), true));

        assert!(guard.blocks_action(t0 + Duration::from_millis(2000), true));
        guard.release_enter(t0 + Duration::from_millis(2050));
        assert!(!guard.blocks_action(t0 + Duration::from_millis(2150), true));
    }

    #[test]
    fn non_enter_input_clears_handoff_cooldown_while_still_blocking_held_enter() {
        let mut guard = PromptEnterGuard::default();
        let t0 = Instant::now();
        guard.arm(t0);
        guard.on_non_enter();
        assert!(!guard.blocks_action(t0 + Duration::from_millis(20), true));
        assert!(guard.blocks_action(t0 + Duration::from_millis(50), true));
        guard.mark_held(t0 + Duration::from_millis(80));
        assert!(guard.blocks_action(t0 + Duration::from_millis(100), true));
    }

    #[test]
    fn a_click_keeps_a_held_enter_blocked() {
        let mut guard = PromptEnterGuard::default();
        let t0 = Instant::now();
        guard.arm(t0);
        assert!(guard.blocks_action(t0 + Duration::from_millis(900), true));
        guard.on_mouse_down();
        assert!(guard.blocks_action(t0 + Duration::from_millis(930), true));
        guard.release_enter(t0 + Duration::from_millis(950));
        assert!(!guard.blocks_action(t0 + Duration::from_millis(1050), true));
    }

    #[test]
    fn a_new_enter_counts_after_a_click() {
        let mut guard = PromptEnterGuard::default();
        let t0 = Instant::now();
        guard.arm(t0);
        guard.on_mouse_down();
        assert!(!guard.blocks_action(t0 + Duration::from_millis(300), true));
    }

    #[test]
    fn thread_composer_enter_outside_prompt_context_is_not_blocked() {
        let mut guard = PromptEnterGuard::default();
        let t0 = Instant::now();
        assert!(!guard.blocks_action(t0, false));
        assert!(!guard.blocks_action(t0 + Duration::from_millis(20), false));
    }

    #[test]
    fn modified_enter_is_not_treated_as_plain_enter() {
        assert!(is_plain_enter(&Keystroke::parse("enter").unwrap()));
        assert!(!is_plain_enter(&Keystroke::parse("shift-enter").unwrap()));
        assert!(!is_plain_enter(&Keystroke::parse("ctrl-enter").unwrap()));
        assert!(!is_plain_enter(&Keystroke::parse("cmd-enter").unwrap()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn composer_sync_and_send_guards() {
        use crate::linux::mock_shell::{draws, runs_in_a_window};
        use meh_client::drafts::Brings;
        use meh_client_mock::Scenario;
        use meh_proto::content::texts;

        const NAME: &str = "composer::tests::composer_sync_and_send_guards";
        runs_in_a_window(NAME, Scenario::default(), async |shell, window, cx| {
            draws(2, window, cx).await;
            let thread = window
                .update(cx, |_, _, cx| match shell.read(cx).at {
                    At::Thread(thread) => thread,
                    _ => panic!("expected an open thread"),
                })
                .unwrap();
            let of = Of::Thread(thread);

            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        shell.hub.update(cx, |hub, _| {
                            let keeper = hub.board.drafts().keeper();
                            let kept = keeper
                                .keep(
                                    "clay.png",
                                    Brings::Bytes(b"\x89PNG\r\n\x1a\n".to_vec()),
                                    meh_client::now_ms(),
                                )
                                .unwrap();
                            hub.board.attaches(&of, kept);
                            hub.board.types(&of, "Here's the clay.");
                        });
                        assert_eq!(shell.composer.field.read(cx).value().as_str(), "");
                        assert_eq!(shell.composer.shown, "");

                        shell.send(window, cx);
                        assert!(
                            shell
                                .hub
                                .read(cx)
                                .board
                                .outbox()
                                .on_their_way(thread)
                                .is_empty(),
                            "stale empty editor must not send attachments without draft text"
                        );
                        assert_eq!(
                            shell.composer.field.read(cx).value().as_str(),
                            "Here's the clay."
                        );

                        shell.send(window, cx);
                        let ids = shell.hub.read(cx).board.outbox().on_their_way(thread);
                        assert_eq!(ids.len(), 1);
                        let unsent = shell.hub.read(cx).board.outbox().get(ids[0]).unwrap();
                        assert_eq!(
                            texts(&unsent.content).collect::<Vec<_>>(),
                            vec!["Here's the clay."]
                        );
                        assert_eq!(shell.composer.field.read(cx).value().as_str(), "");
                    });
                })
                .unwrap();
            draws(2, window, cx).await;

            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        shell.composer.field.update(cx, |field, cx| {
                            field.replace_and_mark_text_in_range(None, "ni", None, window, cx);
                            assert!(field.is_composing());
                        });
                        let before = shell.hub.read(cx).board.outbox().on_their_way(thread).len();
                        shell.send(window, cx);
                        assert_eq!(
                            shell.hub.read(cx).board.outbox().on_their_way(thread).len(),
                            before,
                            "composing IME text must not be sent"
                        );
                        shell.hub.update(cx, |hub, cx| {
                            hub.types(&of, "Returned while composing", cx);
                        });
                        shell.follow_draft(window, cx);
                        assert_eq!(shell.composer.field.read(cx).value().as_str(), "ni");

                        shell.composer.field.update(cx, |field, cx| {
                            field.replace_and_mark_text_in_range(None, "", None, window, cx);
                            assert!(!field.is_composing());
                        });
                    });
                })
                .unwrap();
            draws(2, window, cx).await;
            window
                .update(cx, |_, _, cx| {
                    assert_eq!(
                        shell.read(cx).composer.field.read(cx).value().as_str(),
                        "Returned while composing"
                    );
                })
                .unwrap();

            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        let generation = shell.hub.read(cx).draft_generation(&of);
                        let other = cx.weak_entity();
                        shell.speech(cx).update(cx, |speech, _| {
                            speech.set_talker_for_test(other, of.clone(), generation);
                        });
                        let before = shell.hub.read(cx).board.outbox().on_their_way(thread).len();
                        shell.send(window, cx);
                        assert_eq!(
                            shell.hub.read(cx).board.outbox().on_their_way(thread).len(),
                            before,
                            "send must wait while another window is dictating into this draft"
                        );
                        shell.speech(cx).update(cx, |speech, _| {
                            speech.set_talker_for_test(
                                WeakEntity::new_invalid(),
                                of.clone(),
                                generation,
                            );
                        });
                    });
                })
                .unwrap();

            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        let new_gen = shell.hub.read(cx).draft_generation(&Of::New);
                        let other = cx.weak_entity();
                        shell.speech(cx).update(cx, |speech, _| {
                            speech.set_talker_for_test(other, Of::New, new_gen);
                        });
                        assert!(shell.speech(cx).read(cx).is_talking_in(&Of::New, new_gen));
                        shell.open_prompt("Replacement prompt".into(), None, None, window, cx);
                        let next_gen = shell.hub.read(cx).draft_generation(&Of::New);
                        assert_ne!(next_gen, new_gen);
                        assert!(
                            !shell.speech(cx).read(cx).is_talking_in(&Of::New, next_gen),
                            "replacing the prompt must invalidate an older dictation generation"
                        );
                    });
                })
                .unwrap();

            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        let missing = ThreadId::made_at(9_999);
                        assert!(!shell.says_from_a_screen(
                            missing,
                            &["button".into()],
                            "Fix this",
                            window,
                            cx,
                        ));
                    });
                })
                .unwrap();
        });
    }
}
