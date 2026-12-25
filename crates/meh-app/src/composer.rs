mod lists;
mod skills;

use crate::{
    look::{SLAB, look},
    middle_click::{MiddleClick as _, insert, point_at},
    names::{self, Named as _},
    over::{Kind, then},
    peek,
    shell::{At, Shell},
    ui::{self, Ring as _, Weight, sentence, shortcut},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{InputEvent, Textarea, TextareaState},
    *,
};
use meh_client::{
    agents::turning_on,
    attached,
    board::FilledIn,
    column::Column,
    compose::{self, Start},
    drafts::{Attached, Of, Origin, Written},
    limits,
    outbox::is_starting,
    pleasantries::{Moment, say},
    prompts,
    provider_keys::{could_start_with, has_a_model_on},
    sign_ins, words,
};
use meh_link::{
    api::{StartThread, profiles::Room, sign_ins::SignInTo},
    habitat::{self, Wanted},
    place,
    shared::Where,
};
use meh_proto::{
    event::ModelChoice,
    extension::Notes,
    id::{DeviceId, FileId, ProfileId, ProjectId, QuestionId, ThreadId},
    thread::Needs,
};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

const LONG_PASTE: usize = 2_000;
const MOST_ROWS: usize = 14;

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
                InputEvent::PressEnter { shift: false, .. } => shell.send(window, cx),
                _ => {}
            },
        )
        .detach();
        cx.observe(&field, |shell, _, cx| shell.follow_what_you_type(cx))
            .detach();
        Self {
            field,
            placeholder: String::new(),
            cards: BTreeMap::new(),
            shown: String::new(),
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
}

pub fn draft_of(at: At) -> Option<Of> {
    match at {
        At::Thread(thread) => Some(Of::Thread(thread)),
        At::New(_) => Some(Of::New),
        _ => None,
    }
}

fn card(file: &Attached) -> Card {
    let format = attached::picture(&file.name).and_then(ImageFormat::from_mime_type);
    let is_read = format.is_some() || file.name == attached::PASTED;
    let read = is_read.then(|| file.read().unwrap_or_default());
    let read = read.unwrap_or_default();
    let label = match &*file.name {
        attached::PASTED => {
            let lines = String::from_utf8_lossy(&read).lines().count();
            format!("Pasted text, {}", words::count(lines as u64, "line"))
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
            self.composer.start = project.map_or_else(Start::default, |project| {
                Start::usual(&hub.index, project, hub.prefs.last_place.get(&project))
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
        let text = self.hub.read(cx).drafts().text(&of).to_owned();
        if text != self.composer.shown && !self.composer.field.read(cx).is_composing() {
            self.composer.shown.clone_from(&text);
            self.turns_to(text, window, cx);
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

    fn remember_project(&self, project: ProjectId, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| {
            hub.remember(cx, |prefs| prefs.last_project = Some(project));
        });
    }

    pub fn change_project(
        &mut self,
        project: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.read(cx);
        let last = hub.prefs.last_place.get(&project);
        let start = self.composer.start.for_project(&hub.index, project, last);
        self.at = At::New(Some(project));
        self.composer.added = None;
        self.start_with(|its| *its = start, window, cx);
        self.remember_project(project, cx);
        self.side_opened(window, cx);
        self.tell_pages_whats_around(cx);
        self.focus_main(window, cx);
        cx.notify();
    }

    pub fn start_on_if_it_can(&mut self, on: Where, window: &mut Window, cx: &mut Context<Self>) {
        let mut start = self.composer.start.clone();
        start.pick_place(on);
        if let At::New(Some(project)) = self.at {
            let hub = self.hub.read(cx);
            let last = hub.prefs.last_place.get(&project);
            start = start.for_project(&hub.index, project, last);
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
        self.start_with(|start| start.pick_profile(profile), window, cx);
        let state = &self.hub.read(cx).index.state;
        let its_chats = match self.at {
            At::New(Some(project)) if state.is_for_chats(project) => state.chats_of(profile),
            _ => None,
        };
        if let Some(chats) = its_chats.filter(|chats| self.at != At::New(Some(*chats))) {
            self.change_project(chats, window, cx);
        }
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
        let agent = self
            .profile(cx)
            .and_then(|id| index.state.profiles.get(&id))
            .map(|profile| profile.harness.short_name());
        let listed = match self.at {
            At::Thread(thread) => index.threads.get(&thread),
            _ => None,
        };
        let goes_out = listed.and_then(|listed| listed.status.your_message_goes_out_ms);
        let has_choices = self.has_choice(1, cx);
        let words = match (listed, agent) {
            (None, _) => "What should we work on?".to_owned(),
            _ if let Some(until) = goes_out => {
                format!("Reply. It'll go out at {}", words::clock(until))
            }
            (Some(_), _) if has_choices => "Or answer in your own words".to_owned(),
            (Some(listed), Some(agent))
                if listed.status.needs == Some(Needs::Answer)
                    && listed.summary.secret.is_none() =>
            {
                format!("Answer {agent}")
            }
            (_, Some(agent)) => format!("Reply to {agent}"),
            _ => "Reply".to_owned(),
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
        let At::New(Some(project)) = self.at else {
            return;
        };
        let hub = self.hub.read(cx);
        let last = hub.prefs.last_place.get(&project);
        let mut start = self.composer.start.clone();
        if start.complete(&hub.index, project, last) {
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
        let text = self.composer.field.read(cx).value().trim().to_owned();
        if text.is_empty() && self.attached(cx).is_empty() {
            return;
        }
        let of = draft_of(self.at);
        if of.is_some_and(|of| self.hub.read(cx).is_arriving(&of)) {
            return self.cant("Still attaching a file. Give it a second.", cx);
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
        let of = Of::Thread(thread);
        let is_goal = hub.drafts().would_set_a_goal(&of, &text);
        let asks = listed.summary.question.is_some();
        let is_answer = asks && !is_goal && self.attached(cx).is_empty();
        let project = listed.project;
        if is_answer {
            let replied = self.page.update(cx, |page, cx| {
                page.with_board(cx, |conversation, board| conversation.reply(board, &text))
            });
            if let Err(why) = replied {
                return self.cant(why, cx);
            }
            return self.remember_project(project, cx);
        }
        if !self.can_write_to(thread, window, cx) {
            return;
        }
        let written = match self.written(&Of::Thread(thread), &text, cx) {
            Ok(written) => written,
            Err(why) => return self.cant(sentence(&why), cx),
        };
        self.say_to(thread, written, cx);
        self.remember_project(project, cx);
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
        let can = self.can_write_to(thread, window, cx);
        if can {
            let written = self.hub.read(cx).board.drafts().noted(thread, things, text);
            self.say_to(thread, written, cx);
        }
        can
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
        if is_starting(listed) && !waits_on_the_gateway {
            self.cant("This thread hasn't started yet. Give it a second.", cx);
            return false;
        }
        let (worker, summary) = (listed.worker, listed.summary.clone());
        let profile = summary.profile;
        if let Some(why) = place::why_off(&hub.index, Some(worker), profile) {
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

    fn written(&self, of: &Of, text: &str, cx: &App) -> Result<Written, String> {
        let drafts = self.hub.read(cx).drafts();
        let files: Vec<_> = drafts.attached(of).iter().map(|file| file.id).collect();
        drafts.written(of, text, &files)
    }

    pub fn say_to(&self, thread: ThreadId, written: impl Into<Written>, cx: &mut Context<Self>) {
        self.page.update(cx, |page, cx| {
            page.with_board(cx, |conversation, board| {
                conversation.write(board, thread, written);
            });
        });
    }

    fn render_goal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let of = draft_of(self.at)?;
        let hub = self.hub.read(cx);
        let on = hub.drafts().is_goal(&of);
        let thread = match self.at {
            At::Thread(thread) => Some(thread),
            _ => None,
        };
        if !on && !compose::offers_a_goal(&hub.index, self.worker(cx), thread) {
            return None;
        }
        let tip = match on {
            true => "This is the goal",
            false => "Make this the goal",
        };
        let sets = cx.listener(move |shell, _, window, cx| {
            let hub = shell.hub.clone();
            hub.update(cx, |hub, cx| hub.is_a_goal(&of, !on, cx));
            shell.composer.focus(window, cx);
            cx.notify();
        });
        let button = ui::icon_toggle("goal", "target", tip, on, &self.holes, cx).on_click(sets);
        Some(button.into_any_element())
    }

    fn number_typed(&self, cx: &App) -> Option<usize> {
        let is_goal = draft_of(self.at).is_some_and(|of| self.hub.read(cx).drafts().is_goal(&of));
        if is_goal || !self.attached(cx).is_empty() {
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
        project: ProjectId,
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
        let wanted = (project, Wanted::AS_PICKED);
        let signs_in_on = compose::signs_in_on(index, wanted, profile, &choice.model, &on);
        let signs_in_on = match signs_in_on {
            Ok(signs_in_on) => signs_in_on,
            Err(why) => return self.cant(why, cx),
        };
        let Written { content, origin } = match self.written(&Of::New, &text, cx) {
            Ok(written) => written,
            Err(why) => return self.cant(sentence(&why), cx),
        };
        let last = on.clone();
        let start = StartThread {
            id: ThreadId::made_at(meh_client::now_ms()),
            on,
            project,
            profile,
            choice,
            content,
            parent: None,
            sender: None,
            title: None,
            notes: Notes::new(),
            message: None,
            may_wait: false,
            habitat: None,
        };
        self.hub.update(cx, |hub, cx| {
            hub.remember(cx, |prefs| {
                prefs.last_place.insert(project, last);
            });
        });
        self.launch(start, origin, signs_in_on, window, cx);
    }

    fn launch(
        &mut self,
        start: StartThread,
        origin: Option<Origin>,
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
                conversation.start(board, start, origin);
            });
        });
        self.go(At::Thread(id), window, cx);
        if let Some(device) = signs_in_on {
            self.sign_in_on(device, profile, window, cx);
        }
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
        self.go(At::New(Some(project)), window, cx);
        if self.at != At::New(Some(project)) {
            return;
        }
        let typed = self.composer.field.read(cx).value();
        let text = prompts::put_in(&typed, self.composer.untouched.as_deref(), words);
        self.composer.untouched = (text == words).then(|| words.to_owned());
        self.composer.field.update(cx, |field, cx| {
            let end = text.len();
            field.set_value(lists::content(text), window, cx);
            field.set_selected_range(end..end, cx);
        });
        self.composer_changed(cx);
        self.composer.focus(window, cx);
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
                vec![move || Ok((attached::PASTED.into(), text.into_bytes()))],
                cx,
            );
            taken = true;
        }
        cx.notify();
        taken
    }

    pub fn say_below(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.field.update(cx, |field, cx| {
            let text = compose::below(&field.value(), words);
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
        let options = PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        };
        let asked = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |shell, cx| {
            if let Ok(Ok(Some(paths))) = asked.await {
                let _ = shell.update(cx, |shell, cx| shell.attach_files(paths, cx));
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
        let here = self.composer.field.focus_handle(cx).is_focused(window);
        self.running(cx)
            .filter(|_| self.is_composer_empty(cx) && (here || !is_typing))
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
            _ => left
                .as_ref()
                .and_then(|(name, room)| limits::notice(name, room, false, now)),
        };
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
            .children(names::off(empty))
            .tooltip(ui::tip(
                format!("Send. {} for a new line", shortcut("Enter")),
                &self.holes,
            ))
            .when_some(send_at, |button, until| {
                button
                    .w_auto()
                    .px(px(10.))
                    .text_size(ui::CONTROL)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if looks_off { look.faint } else { look.ink })
                    .child(format!("Send at {}", words::when(until, now)))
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
        let column = self.column();
        let bleed = px(column.bleed);
        let margin = px(column.beside_ground());
        let widest = px(column.widest_ground());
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
            .children(self.render_goal(cx))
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
            .p(px(11.))
            .children(self.render_attached(cx))
            .child(
                div()
                    .mx(bleed - px(21.))
                    .text_size(px(15.))
                    .line_height(px(23.))
                    .on_middle_click_paste(pastes)
                    .child(field)
                    .children(names::spot("Message")),
            )
            .child(chips)
            .child(self.holes.record())
            .child(self.spots.record_borderless("composer".into()))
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
            .when(is_new || !self.can_join, |area| area.pt(px(4.)))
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
        let Some(FilledIn { project, start, .. }) = filled else {
            return;
        };
        self.go(At::New(Some(project)), window, cx);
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
        let has_room_to_peek = self.room.get() >= px(peek::WIDTH + words_need);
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
                    None => attached::picture(&file.name)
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
    let failed = |why: &dyn std::fmt::Display| attached::failed(&name, &why.to_string());
    let about = std::fs::metadata(path).map_err(|error| failed(&error))?;
    if about.is_dir() {
        return Err(failed(&"it's a folder"));
    }
    attached::fits(&name, about.len())?;
    let bytes = std::fs::read(path).map_err(|error| failed(&error))?;
    Ok((name, bytes))
}
