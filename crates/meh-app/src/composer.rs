use crate::{
    asking::Asking,
    look::{SLAB, look},
    names::{self, Named as _},
    over::{Kind, then},
    page::Page,
    peek,
    shell::{At, Shell},
    ui::{self, Ring as _, Weight, sentence, shortcut},
};
use base64::prelude::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{InputEvent, Textarea, TextareaState},
    *,
};
use meh_client::{
    compose::{self, Start},
    limits,
    pleasantries::{Moment, say},
    sending::{self, Unconfirmed, is_starting},
    sidebar,
    words::{self, Room},
};
use meh_link::{
    api::{StartThread, ThreadCommand, for_worker},
    place,
    shared::Where,
};
use meh_proto::{
    content::{Block, Data},
    event::ModelChoice,
    extension::Notes,
    id::{DeviceId, MessageId, ProfileId, ProjectId, QuestionId, ThreadId},
    profile::Model,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::Duration,
};

const MOST_BYTES: u64 = 20 * 1024 * 1024;
const LONG_PASTE: usize = 2_000;
const MOST_ROWS: usize = 14;
const WIDEST: f32 = 700.;
const MODELS_AGAIN_AFTER: Duration = Duration::from_secs(10);

#[derive(Clone)]
pub struct Attached {
    name: String,
    block: Block,
    picture: Option<std::sync::Arc<Image>>,
}

pub struct Composer {
    pub field: Entity<TextareaState>,
    placeholder: String,
    attached: Vec<Attached>,
    pub start: Start,
    pub choice: Option<ModelChoice>,
    asked: BTreeSet<(DeviceId, ProfileId)>,
    unconfirmed: Unconfirmed,
    put_away: BTreeMap<String, Vec<Attached>>,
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
                InputEvent::Change => shell.composer_changed(cx),
                InputEvent::PressEnter {
                    secondary: true, ..
                } => field.update(cx, |field, cx| field.insert("\n", window, cx)),
                InputEvent::PressEnter { shift: false, .. } => shell.send(window, cx),
                _ => {}
            },
        )
        .detach();
        Self {
            field,
            placeholder: String::new(),
            attached: vec![],
            start: Start::default(),
            choice: None,
            asked: BTreeSet::new(),
            unconfirmed: Unconfirmed::default(),
            put_away: BTreeMap::new(),
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Shell>) {
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }
}

pub fn draft_key(at: At) -> Option<String> {
    match at {
        At::Thread(thread) => Some(thread.to_string()),
        At::New(_) => Some(compose::NEW.to_owned()),
        _ => None,
    }
}

fn blocks(attached: &[Attached], text: &str) -> Vec<Block> {
    let files = attached.iter().map(|attached| attached.block.clone());
    let text = (!text.is_empty()).then(|| Block::text(text));
    files.chain(text).collect()
}

fn above(text: String, typed: &str) -> String {
    match (text.is_empty(), typed.trim().is_empty()) {
        (_, true) => text,
        (true, false) => typed.to_owned(),
        (false, false) => format!("{text}\n\n{typed}"),
    }
}

impl Shell {
    pub fn composer_changed(&mut self, cx: &mut Context<Self>) {
        let Some(key) = draft_key(self.at) else {
            return;
        };
        let text = self.composer.field.read(cx).value().to_string();
        match self.at {
            At::Thread(thread) => self.composer.unconfirmed.thread_changed(thread, &text),
            _ => self.composer.unconfirmed.start_changed(&text),
        }
        if let Some(peek) = self.peek.as_ref().filter(|_| !text.is_empty()) {
            peek.update(cx, |peek, cx| peek.read_along(cx));
            self.tips.update(cx, |tips, cx| tips.stay(cx));
        }
        self.hub.update(cx, |hub, cx| {
            hub.remember(cx, |prefs| {
                if text.trim().is_empty() {
                    prefs.drafts.remove(&key);
                } else {
                    prefs.drafts.insert(key, text);
                }
            });
        });
        cx.notify();
    }

    pub fn fill_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.attached.clear();
        self.composer.choice = None;
        let Some(key) = draft_key(self.at) else {
            return;
        };
        self.composer.attached = self.composer.put_away.remove(&key).unwrap_or_default();
        let hub = self.hub.read(cx);
        let draft = hub.prefs.drafts.get(&key).cloned().unwrap_or_default();
        if let At::New(project) = self.at {
            self.composer.start = project.map_or_else(Start::default, |project| {
                Start::usual(&hub.index, project, hub.prefs.last_place.get(&project))
            });
        }
        let fewest_rows = if matches!(self.at, At::New(_)) { 3 } else { 1 };
        self.composer.field.update(cx, |field, cx| {
            field.set_auto_grow(fewest_rows, MOST_ROWS, cx);
            field.set_value(draft, window, cx);
        });
        self.ask_for_models(window, cx);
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
        if start.profile != self.composer.start.profile {
            self.composer.choice = None;
        }
        self.composer.start = start;
        self.at = At::New(Some(project));
        self.remember_project(project, cx);
        self.side_opened(window, cx);
        self.tell_page_names(cx);
        self.focus_main(window, cx);
        self.ask_for_models(window, cx);
        cx.notify();
    }

    fn update_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let agent = self
            .profile(cx)
            .and_then(|id| index.state.profiles.get(&id))
            .map(|profile| profile.harness.short_name());
        let summary = match self.at {
            At::Thread(thread) => index.threads.get(&thread).map(|listed| &listed.summary),
            _ => None,
        };
        let has_choices = self.has_choice(1, cx);
        let words = match (summary, agent) {
            (None, _) => "What should we work on?".to_owned(),
            (Some(summary), _)
                if !summary.goes_on_when_told()
                    && let Some(until) = summary.paused_until_ms =>
            {
                format!("Reply. It'll go out at {}", words::clock(until))
            }
            (Some(_), _) if has_choices => "Or answer in your own words".to_owned(),
            (Some(summary), Some(agent)) if summary.question.is_some() => format!("Answer {agent}"),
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
        let At::New(Some(project)) = self.at else {
            return;
        };
        let hub = self.hub.read(cx);
        let last = hub.prefs.last_place.get(&project);
        if self.composer.start.complete(&hub.index, project, last) {
            self.ask_for_models(window, cx);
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
            At::New(Some(project)) => self.composer.choice.clone().or_else(|| {
                let profile = self.composer.start.profile?;
                Some(compose::choice(
                    &hub.index,
                    project,
                    profile,
                    self.models_of(profile),
                ))
            }),
            _ => None,
        }
    }

    pub fn models_of(&self, profile: ProfileId) -> &[Model] {
        self.models.get(&profile).map_or(&[], Vec::as_slice)
    }

    pub fn know_models(&mut self, profile: ProfileId, models: Vec<Model>, cx: &mut Context<Self>) {
        self.models.insert(profile, models.clone());
        self.hub.update(cx, |hub, cx| {
            let profiles = hub.index.state.profiles.clone();
            hub.remember(cx, |prefs| {
                prefs.models.insert(profile, models);
                let known = |id: &ProfileId| *id == profile || profiles.contains_key(id);
                prefs.models.retain(|id, _| known(id));
            });
            cx.notify();
        });
    }

    pub fn ask_for_models(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((worker, profile)) = self.worker(cx).zip(self.profile(cx)) {
            self.ask_for_models_of(profile, worker, window, cx);
        }
    }

    pub fn ask_for_models_of(
        &mut self,
        profile: ProfileId,
        worker: DeviceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let ready = hub.cut_off().is_none()
            && index.workers.get(&worker).is_some_and(|info| info.online)
            && compose::is_signed_in(index, worker, profile);
        if !ready || !self.composer.asked.insert((worker, profile)) {
            return;
        }
        let asked = link.ask_worker(worker, for_worker::Models { profile });
        self.ask_either(
            asked,
            window,
            cx,
            move |shell, models, _, cx| match models {
                Ok(models) => {
                    shell.know_models(profile, models, cx);
                }
                Err(_) => shell.ask_for_models_later(profile, worker, cx),
            },
        );
    }

    fn ask_for_models_later(
        &mut self,
        profile: ProfileId,
        worker: DeviceId,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(MODELS_AGAIN_AFTER).await;
            let _ = shell.update(cx, |shell, cx| {
                shell.composer.asked.remove(&(worker, profile));
                cx.notify();
            });
        })
        .detach();
    }

    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.talks_here().is_some() {
            return self.stop_talking(cx);
        }
        let text = self.composer.field.read(cx).value().trim().to_owned();
        if text.is_empty() && self.composer.attached.is_empty() {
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
        if let Some(words) = hub.cut_off() {
            return self.cant(words, cx);
        }
        if !sidebar::is_online(&hub.index, listed) {
            let name = hub.device_name(listed.worker);
            let words =
                format!("{name} is offline. Your message is still here, so try again later.");
            return self.cant(words, cx);
        }
        if is_starting(listed) {
            let words = "Still setting up this thread's worktree. Give it a second.";
            return self.cant(words, cx);
        }
        let project = listed.project;
        if listed.summary.question.is_some() && self.composer.attached.is_empty() {
            if let Some(page) = &self.page {
                page.read(cx).reply(&text);
            }
            self.remember_project(project, cx);
            return self.clear_composer(window, cx);
        }
        let (worker, summary) = (listed.worker, listed.summary.clone());
        let profile = summary.profile;
        if !compose::is_signed_in(&hub.index, worker, profile) {
            let Some(shared) = hub.index.state.profiles.get(&profile) else {
                let words = "This thread's profile was removed, so it can't take new messages.";
                return self.cant(words, cx);
            };
            let place = if shared.account.is_shared() {
                "Your gateway".to_owned()
            } else {
                hub.device_name(worker)
            };
            return self.confirm(
                format!("Sign in to {}?", shared.name),
                format!("{place} got signed out. Your message is still here."),
                "Sign in",
                then(move |shell, window, cx| shell.sign_in_to(profile, window, cx)),
                window,
                cx,
            );
        }
        if self.link(cx).is_none() {
            return;
        }
        let (content, attached) = self.content(&text);
        self.say_to(thread, content, window, cx, move |shell, window, cx| {
            shell.put_back(At::Thread(thread), text, attached, window, cx);
        });
        self.remember_project(project, cx);
        self.clear_composer(window, cx);
    }

    pub fn carry_on(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        let content = vec![Block::text("Carry on where you left off.")];
        self.say_to(thread, content, window, cx, |_, _, _| {});
    }

    pub fn say_to(
        &mut self,
        thread: ThreadId,
        content: Vec<Block>,
        window: &mut Window,
        cx: &mut Context<Self>,
        wasnt_sent: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let threads = &self.hub.read(cx).index.threads;
        let (Some(link), Some(summary)) = (
            self.link(cx),
            threads.get(&thread).map(|listed| listed.summary.clone()),
        ) else {
            return;
        };
        let now = meh_client::now_ms();
        let id = self.composer.unconfirmed.message(thread, &content, now);
        let number = self.page.as_ref().map(|page| {
            page.update(cx, |page, _| {
                page.latest();
                page.sends(thread, &summary, Some(id), &content)
            })
        });
        let asking = Asking::message(thread, id);
        let command = ThreadCommand::Send {
            id: Some(id),
            content: content.clone(),
            from: None,
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "the page shows the message while it is sent"
        )]
        let sent = asking.within(|| link.tell_thread(thread, command));
        if let Some(page) = &self.page {
            page.update(cx, |page, _| page.asks(asking));
        }
        self.ask_either(sent, window, cx, move |shell, answer, window, cx| {
            if let (Some(page), Some(number)) = (&shell.page, number) {
                page.update(cx, |page, _| match &answer {
                    Ok(_) => page.sent(thread, number),
                    Err(_) => {
                        page.wasnt_asked(thread);
                        page.wasnt_sent(number);
                    }
                });
            }
            let page = shell.page.as_ref();
            let arrived = page.is_some_and(|page| page.read(cx).has_message(thread, id));
            if let (Err(error), false) = (answer, arrived) {
                shell.failed("Couldn't send that", &error, cx);
                wasnt_sent(shell, window, cx);
                let unconfirmed = &mut shell.composer.unconfirmed;
                unconfirmed.message_failed(thread, id, content);
            }
        });
    }

    fn number_typed(&self, cx: &App) -> Option<usize> {
        if !self.composer.attached.is_empty() {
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
        let page = self.page.as_ref()?.read(cx);
        let listed = self.hub.read(cx).index.threads.get(&thread)?;
        listed.summary.question.filter(|_| page.is_shown())
    }

    fn has_choice(&self, number: usize, cx: &App) -> bool {
        self.question(cx)
            .zip(self.page.as_ref())
            .is_some_and(|(question, page)| page.read(cx).choice(question, number).is_some())
    }

    fn start_thread(
        &mut self,
        project: ProjectId,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(words) = self.hub.read(cx).cut_off() {
            return self.cant(words, cx);
        }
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
        let worker = match place::pick(&self.hub.read(cx).index, project, profile, &on) {
            Ok(worker) => worker,
            Err(why) => return self.cant(sentence(&why), cx),
        };
        let last = on.clone();
        let (content, attached) = self.content(&text);
        let start = self.composer.unconfirmed.start(StartThread {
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
        });
        let before = (self.composer.start.clone(), self.composer.choice.clone());
        self.hub.update(cx, |hub, cx| {
            hub.remember(cx, |prefs| {
                prefs.last_place.insert(project, last);
            });
        });
        self.clear_composer(window, cx);
        self.launch(
            start,
            worker,
            window,
            cx,
            move |shell, start, window, cx| {
                shell.didnt_start(start.id, project, before, window, cx);
                shell.put_back(At::New(Some(project)), text, attached, window, cx);
                shell.composer.unconfirmed.start_failed(start);
            },
        );
    }

    pub fn start_like(
        &mut self,
        thread: ThreadId,
        title: String,
        text: String,
        notes: Notes,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(words) = self.hub.read(cx).cut_off() {
            return self.cant(words, cx);
        }
        let index = &self.hub.read(cx).index;
        let Some(listed) = index.threads.get(&thread) else {
            return;
        };
        let on = Where::Computer { id: listed.worker };
        let (project, profile) = (listed.project, listed.summary.profile);
        let worker = match place::pick(index, project, profile, &on) {
            Ok(worker) => worker,
            Err(why) => return self.cant(sentence(&why), cx),
        };
        let start = StartThread {
            id: ThreadId::made_at(meh_client::now_ms()),
            on,
            project,
            profile,
            choice: listed.summary.choice.clone(),
            content: vec![Block::text(text)],
            parent: None,
            sender: None,
            title: Some(title),
            notes,
        };
        self.launch(
            start,
            worker,
            window,
            cx,
            move |shell, start, window, cx| {
                if let Some(page) = &shell.page {
                    page.update(cx, |page, _| page.didnt_start(start.id));
                }
                if shell.at == At::Thread(start.id) {
                    shell.go_back_to(At::Thread(thread), window, cx);
                }
            },
        );
    }

    fn launch(
        &mut self,
        start: StartThread,
        worker: DeviceId,
        window: &mut Window,
        cx: &mut Context<Self>,
        didnt: impl FnOnce(&mut Self, StartThread, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(link) = self.link(cx) else {
            return;
        };
        let id = start.id;
        let listed = sending::listed(&start, worker, meh_client::now_ms());
        if let Some(listed) = listed {
            if let Some(page) = &self.page {
                page.update(cx, |page, _| {
                    page.starts(id, &listed.summary, &start.content)
                });
            }
            self.hub
                .update(cx, |hub, _| hub.thread_starts(&start, listed));
            self.go(At::Thread(id), window, cx);
        }
        let asking = Asking::thread(id);
        let asked = asking.within(|| link.start_thread(start.clone()));
        if let Some(page) = &self.page {
            page.update(cx, |page, _| page.asks(asking));
        }
        self.ask_either(asked, window, cx, move |shell, answer, window, cx| {
            let failed = answer.is_err() && shell.hub.update(cx, |hub, _| hub.thread_failed(id));
            if let (Err(error), true) = (answer, failed) {
                shell.failed("Couldn't start that", &error, cx);
                return didnt(shell, start, window, cx);
            }
            if let Some(page) = &shell.page {
                page.update(cx, |page, cx| page.started(id, cx));
            }
            shell.side_started(id, window, cx);
        });
    }

    fn didnt_start(
        &mut self,
        thread: ThreadId,
        project: ProjectId,
        (start, choice): (Start, Option<ModelChoice>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(page) = &self.page {
            page.update(cx, |page, _| page.didnt_start(thread));
        }
        if self.at == At::Thread(thread) {
            self.go_back_to(At::New(Some(project)), window, cx);
            (self.composer.start, self.composer.choice) = (start, choice);
        }
    }

    fn content(&mut self, text: &str) -> (Vec<Block>, Vec<Attached>) {
        let attached = std::mem::take(&mut self.composer.attached);
        (blocks(&attached, text), attached)
    }

    pub fn message_arrived(
        &mut self,
        thread: ThreadId,
        id: MessageId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(content) = self.composer.unconfirmed.arrived(thread, id) {
            self.take_back(At::Thread(thread), &content, window, cx);
        }
    }

    pub fn start_arrived(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        if let Some(start) = self.composer.unconfirmed.started(index) {
            let at = At::New(Some(start.project));
            self.take_back(at, &start.content, window, cx);
            self.done_unseen("Never mind, that thread did start", cx);
        }
    }

    fn take_back(
        &mut self,
        at: At,
        content: &[Block],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = draft_key(at) else { return };
        if draft_key(self.at).as_ref() == Some(&key) {
            let text = self.composer.field.read(cx).value().trim().to_owned();
            if blocks(&self.composer.attached, &text) == content {
                self.composer.attached.clear();
                self.clear_composer(window, cx);
            }
            return;
        }
        let draft = self.hub.read(cx).prefs.drafts.get(&key).cloned();
        let files = self
            .composer
            .put_away
            .get(&key)
            .map_or(&[][..], Vec::as_slice);
        if blocks(files, draft.unwrap_or_default().trim()) == content {
            self.composer.put_away.remove(&key);
            self.hub.update(cx, |hub, cx| {
                hub.remember(cx, |prefs| {
                    prefs.drafts.remove(&key);
                });
            });
        }
    }

    fn clear_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.focus(window, cx);
        self.composer
            .field
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.composer_changed(cx);
    }

    fn put_back(
        &mut self,
        at: At,
        text: String,
        mut attached: Vec<Attached>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = draft_key(at) else { return };
        if draft_key(self.at).as_ref() == Some(&key) {
            let text = above(text, &self.composer.field.read(cx).value());
            attached.append(&mut self.composer.attached);
            self.composer.attached = attached;
            self.composer
                .field
                .update(cx, |field, cx| field.set_value(text, window, cx));
            return self.composer_changed(cx);
        }
        if !attached.is_empty() {
            self.composer.put_away.insert(key.clone(), attached);
        }
        self.hub.update(cx, |hub, cx| {
            hub.remember(cx, |prefs| {
                let typed = prefs.drafts.remove(&key).unwrap_or_default();
                let text = above(text, &typed);
                if !text.is_empty() {
                    prefs.drafts.insert(key, text);
                }
            });
        });
    }

    fn attach_files(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |shell, cx| {
            for path in paths {
                let read = cx.background_spawn(async move { read_file(&path) }).await;
                let _ = shell.update(cx, |shell, cx| match read {
                    Ok(attached) => {
                        shell.composer.attached.push(attached);
                        cx.notify();
                    }
                    Err(error) => shell.failed("Couldn't attach that", &error, cx),
                });
            }
        })
        .detach();
    }

    fn pasted(
        &mut self,
        item: &ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut taken = false;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    let name = format!("image.{}", image.format.extension());
                    self.composer.attached.push(attach_image(
                        name,
                        image.format,
                        image.bytes.clone(),
                    ));
                    taken = true;
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    self.attach_files(paths.paths().to_vec(), window, cx);
                    taken = true;
                }
                ClipboardEntry::String(_) => {}
            }
        }
        let text = item
            .text()
            .filter(|text| !taken && text.chars().nth(LONG_PASTE).is_some());
        if let Some(text) = text {
            let lines = words::count(text.lines().count() as u64, "line");
            self.composer.attached.push(Attached {
                name: format!("Pasted text, {lines}"),
                block: Block::Resource {
                    uri: "file:///pasted.txt".into(),
                    mime: "text/plain".into(),
                    data: Data::Text(text),
                },
                picture: None,
            });
            taken = true;
        }
        cx.notify();
        taken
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
                let _ = shell.update_in(cx, |shell, window, cx| {
                    shell.attach_files(paths, window, cx)
                });
            }
        })
        .detach();
    }

    fn bleed(&self) -> Pixels {
        if self.room.get() <= px(520.) {
            px(10.)
        } else {
            px(12.)
        }
    }

    pub fn margin(&self) -> Pixels {
        if self.room.get() <= px(520.) {
            px(16.)
        } else {
            px(24.)
        }
    }

    fn running(&self, cx: &App) -> Option<ThreadId> {
        let At::Thread(thread) = self.at else {
            return None;
        };
        let listed = self.hub.read(cx).index.threads.get(&thread)?;
        listed.summary.is_busy().then_some(thread)
    }

    fn is_composer_empty(&self, cx: &App) -> bool {
        self.composer.field.read(cx).value().trim().is_empty() && self.composer.attached.is_empty()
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

    fn has_a_queue(&self, cx: &App) -> bool {
        let page = self.page.as_ref().map(|page| page.read(cx));
        matches!(self.at, At::Thread(_)) && page.is_some_and(Page::has_a_queue)
    }

    fn render_stop(&self, thread: ThreadId, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let tip = if self.has_a_queue(cx) {
            "Stop and send what's waiting. Or press Esc twice"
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
            .child(div().size(px(10.)).rounded(px(2.)).bg(look.ink))
            .on_click(cx.listener(move |shell, click: &ClickEvent, window, cx| {
                shell.composer.focus(window, cx);
                let is_the_rest_of_a_double_click_on_send = click.click_count() > 1;
                if !is_the_rest_of_a_double_click_on_send {
                    shell.tell(thread, ThreadCommand::Interrupt, cx);
                }
            }))
            .into_any_element()
    }

    pub fn render_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        self.ask_for_models(window, cx);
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
            .on_paste(move |item, window, cx| {
                shell
                    .update(cx, |shell, cx| shell.pasted(item, window, cx))
                    .unwrap_or(false)
            });
        let now = meh_client::now_ms();
        let left = self.room_left(cx);
        let others = matches!(self.at, At::New(Some(project)) if {
            let on = self.composer.start.on.as_ref();
            let (all, _) = compose::candidates(&hub.index, project, on, now);
            all.iter().any(|other| {
                Some(other.profile) != self.composer.start.profile
                    && other.signed_in
                    && !other.room.is_out()
            })
        });
        let out = left
            .as_ref()
            .and_then(|(name, room)| limits::notice(name, room, others, now));
        let offers = out.is_some() && others;
        let notice = out.or_else(|| match self.at {
            At::New(project) => project
                .and_then(|project| compose::notice(&hub.index, project, &self.composer.start))
                .or_else(|| self.why_no_agent_is_ready(cx)),
            _ => None,
        });
        self.can_join = notice.is_none();
        let joined = self.can_join && (self.has_a_queue(cx) || self.question(cx).is_some());
        let number = self.number_typed(cx);
        if let Some(page) = &self.page {
            page.update(cx, |page, _| page.set_number(number));
        }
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
                    .text_size(px(13.))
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
                    div()
                        .flex_none()
                        .px(px(6.))
                        .child("Esc again to stop")
                        .into_any_element()
                });
                (asks, self.render_stop(thread, cx))
            }
            Some(thread) => {
                let stop = ui::button("stop-beside", "Stop", Weight::Quiet, cx)
                    .text_color(look.quiet)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.tell(thread, ThreadCommand::Interrupt, cx)
                    }))
                    .into_any_element();
                (Some(stop), send.into_any_element())
            }
            None => (None, send.into_any_element()),
        };
        let place = self.chips.clone();
        let bleed = self.bleed();
        let margin = self.margin() - bleed;
        let widest = px(WIDEST) + bleed * 2.;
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
                    .child(field)
                    .children(names::spot("Message")),
            )
            .child(chips)
            .child(self.holes.record())
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(look.raise_3))
            .on_drop(cx.listener(|shell, paths: &ExternalPaths, window, cx| {
                shell.attach_files(paths.paths().to_vec(), window, cx);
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
                .text_size(px(13.))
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

    pub fn render_tip(&self) -> Div {
        let bleed = self.bleed();
        div()
            .flex()
            .justify_center()
            .px(self.margin() - bleed)
            .child(
                div()
                    .w_full()
                    .max_w(px(WIDEST) + bleed * 2.)
                    .px(bleed)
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
        if self.composer.attached.is_empty() {
            return None;
        }
        let look = look(cx);
        let cards = self
            .composer
            .attached
            .iter()
            .enumerate()
            .map(|(at, attached)| {
                let picture = attached.picture.clone().map(|picture| {
                    img(picture)
                        .size(px(34.))
                        .rounded(px(5.))
                        .object_fit(ObjectFit::Cover)
                        .into_any_element()
                });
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
                    .child(
                        div()
                            .max_w(px(180.))
                            .truncate()
                            .child(attached.name.clone()),
                    )
                    .child(
                        ui::icon_button(("detach", at), "x", "Remove", &self.holes, cx)
                            .size(px(22.))
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                shell.composer.attached.remove(at);
                                cx.notify();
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

fn attach_image(name: String, format: ImageFormat, bytes: Vec<u8>) -> Attached {
    let data = Data::Base64(BASE64_STANDARD.encode(&bytes));
    let block = Block::Image {
        mime: format.mime_type().into(),
        data,
        name: Some(name.clone()),
        size: None,
    };
    Attached {
        name,
        block,
        picture: Some(std::sync::Arc::new(Image::from_bytes(format, bytes))),
    }
}

fn read_file(path: &std::path::Path) -> Result<Attached, String> {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let failed = |why: String| format!("Couldn't attach {name}: {why}");
    let size = std::fs::metadata(path).map_err(|e| failed(e.to_string()))?;
    if size.is_dir() {
        return Err(failed("it's a folder".into()));
    }
    if size.len() > MOST_BYTES {
        return Err(failed(format!(
            "it's {}, and the limit is 20 MB",
            words::bytes(size.len())
        )));
    }
    let bytes = std::fs::read(path).map_err(|e| failed(e.to_string()))?;
    let ending = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let image = match ending.as_str() {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "webp" => Some(ImageFormat::Webp),
        "gif" => Some(ImageFormat::Gif),
        _ => None,
    };
    if let Some(format) = image {
        return Ok(attach_image(name, format, bytes));
    }
    let (mime, data) = match String::from_utf8(bytes) {
        Ok(text) => {
            let mime = match ending.as_str() {
                "html" | "htm" => "text/html",
                "md" => "text/markdown",
                "json" => "application/json",
                "csv" => "text/csv",
                _ => "text/plain",
            };
            (mime, Data::Text(text))
        }
        Err(bytes) => {
            let mime = if ending == "pdf" {
                "application/pdf"
            } else {
                "application/octet-stream"
            };
            (mime, Data::Base64(BASE64_STANDARD.encode(bytes.as_bytes())))
        }
    };
    let block = Block::Resource {
        uri: format!("file:///{name}"),
        mime: mime.into(),
        data,
    };
    Ok(Attached {
        name,
        block,
        picture: None,
    })
}
