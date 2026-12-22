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
use base64::prelude::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{InputEvent, Textarea, TextareaState},
    *,
};
use meh_client::{
    agents::turning_on,
    attached,
    blocks::decode,
    column::Column,
    compose::{self, Start},
    limits,
    outbox::is_starting,
    pleasantries::{Moment, say},
    prompts, sign_ins, words,
};
use meh_link::{
    api::{StartThread, profiles::Room, sign_ins::SignInTo},
    habitat, place,
    shared::Where,
};
use meh_proto::{
    content::{Block, Data},
    event::ModelChoice,
    extension::Notes,
    id::{DeviceId, ProfileId, ProjectId, QuestionId, ThreadId},
    thread::Needs,
};
use std::{collections::BTreeMap, path::PathBuf};

const LONG_PASTE: usize = 2_000;
const MOST_ROWS: usize = 14;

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
    start: Start,
    untouched: Option<String>,
    put_away: BTreeMap<String, Vec<Attached>>,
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
            attached: vec![],
            start: Start::default(),
            untouched: None,
            put_away: BTreeMap::new(),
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

pub fn draft_key(at: At) -> Option<String> {
    match at {
        At::Thread(thread) => Some(thread.to_string()),
        At::New(_) => Some(compose::NEW.to_owned()),
        _ => None,
    }
}

fn blocks(files: &[Attached], text: &str) -> Vec<Block> {
    attached::with_text(files.iter().map(|file| file.block.clone()), text)
}

impl Shell {
    pub fn composer_changed(&mut self, cx: &mut Context<Self>) {
        let Some(key) = draft_key(self.at) else {
            return;
        };
        let text = self.composer.field.read(cx).value().to_string();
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
            field.set_value(lists::content(draft), window, cx);
        });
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
        let is_answer = listed.summary.question.is_some() && self.composer.attached.is_empty();
        let waits_on_the_gateway = hub.index.starting.contains_key(&thread);
        if is_starting(listed) && !waits_on_the_gateway {
            let words = "This thread hasn't started yet. Give it a second.";
            return self.cant(words, cx);
        }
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
        let (worker, summary) = (listed.worker, listed.summary.clone());
        let profile = summary.profile;
        if let Some(why) = place::why_off(&hub.index, Some(worker), profile) {
            let Some(undo) = turning_on(&hub.index, profile) else {
                return self.cant(why, cx);
            };
            return self.confirm(
                why,
                "Your message is still here.",
                undo.words,
                then(move |shell, _, cx| shell.change(undo.change.clone(), cx)),
                window,
                cx,
            );
        }
        let kind = hub.index.lives_in(thread).unwrap_or_default();
        if !waits_on_the_gateway && !habitat::is_signed_in_on(&hub.index, kind, worker, profile) {
            if let Err(why) = habitat::suits_device(&hub.index, kind, worker) {
                return self.cant(sentence(&why), cx);
            }
            let shared = match hub.index.state.profile(profile) {
                Ok(shared) => shared,
                Err(why) => return self.cant(sentence(why), cx),
            };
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
            return self.confirm(
                title,
                why,
                sign_ins::button(&shared.account),
                then(move |shell, window, cx| shell.sign_in_to(profile, window, cx)),
                window,
                cx,
            );
        }
        if self.link(cx).is_none() {
            return;
        }
        let content = self.content(&text);
        self.say_to(thread, content, cx);
        self.remember_project(project, cx);
        self.clear_composer(window, cx);
        self.keep_now(cx);
    }

    pub fn say_to(&self, thread: ThreadId, content: Vec<Block>, cx: &mut Context<Self>) {
        self.page.update(cx, |page, cx| {
            page.with_board(cx, |conversation, board| {
                conversation.write(board, thread, content);
            });
        });
    }

    pub fn keep_now(&self, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| hub.save(cx));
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
        let model = Some(&*choice.model);
        let refused = place::pick(index, project, profile, model, &on).err();
        if let Some(why) = refused.filter(|why| !why.may_be_later()) {
            let waits = place::pick_or_wait_for_a_sign_in(index, project, profile, model, &on);
            return match waits {
                Ok(worker) => self.sign_in_on(worker, profile, window, cx),
                Err(_) => self.cant(sentence(&why.words), cx),
            };
        }
        let last = on.clone();
        let start = StartThread {
            id: ThreadId::made_at(meh_client::now_ms()),
            on,
            project,
            profile,
            choice,
            content: self.content(&text),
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
        self.clear_composer(window, cx);
        self.launch(start, window, cx);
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
        let index = &self.hub.read(cx).index;
        let Some(listed) = index.threads.get(&thread) else {
            return;
        };
        let on = Where::Computer { id: listed.worker };
        let (project, profile) = (listed.project, listed.summary.profile);
        let model = Some(&*listed.summary.choice.model);
        let wanted = index.split_off_from(thread);
        let kind = wanted.on(&index.state, project, listed.worker);
        let refused = place::pick_signed_in(index, (project, wanted), profile, model, &on).err();
        if let Some(why) = refused.filter(|why| !why.may_be_later()) {
            return self.cant(sentence(&why.words), cx);
        }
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
            message: None,
            may_wait: false,
            habitat: Some(kind),
        };
        self.launch(start, window, cx);
    }

    fn launch(&mut self, start: StartThread, window: &mut Window, cx: &mut Context<Self>) {
        if self.link(cx).is_none() {
            return;
        }
        let id = start.id;
        self.page.update(cx, |page, cx| {
            page.with_board(cx, |conversation, board| {
                conversation.start(board, start);
            });
        });
        self.go(At::Thread(id), window, cx);
        self.keep_now(cx);
    }

    fn content(&mut self, text: &str) -> Vec<Block> {
        blocks(&std::mem::take(&mut self.composer.attached), text)
    }

    fn clear_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.focus(window, cx);
        self.composer
            .field
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.composer_changed(cx);
    }

    pub fn put_back(
        &mut self,
        at: At,
        words: &str,
        mut attached: Vec<Attached>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = draft_key(at) else { return };
        if draft_key(self.at).as_ref() == Some(&key) {
            let text = compose::above(words, &self.composer.field.read(cx).value());
            attached.append(&mut self.composer.attached);
            self.composer.attached = attached;
            self.change_above(text, window, cx);
            return self.composer_changed(cx);
        }
        if !attached.is_empty() {
            self.composer.put_away.insert(key.clone(), attached);
        }
        self.hub.update(cx, |hub, cx| {
            hub.change_draft(key, |typed| compose::above(words, typed), cx);
        });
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

    fn change_above(&self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.field.update(cx, |field, cx| {
            let (selected, before) = (field.selected_range(), field.value().len());
            let now = text.len();
            field.set_value(lists::content(text), window, cx);
            let moved = |at: usize| now.saturating_sub(before - at);
            field.set_selected_range(moved(selected.start)..moved(selected.end), cx);
        });
    }

    pub fn take_words(&mut self, at: At, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = draft_key(at) else { return };
        if draft_key(self.at).as_ref() == Some(&key) {
            let typed = self.composer.field.read(cx).value();
            let left = compose::without(words, &typed);
            if left != *typed {
                self.change_above(left, window, cx);
                self.composer_changed(cx);
            }
            return;
        }
        self.hub.update(cx, |hub, cx| {
            hub.change_draft(key, |typed| compose::without(words, typed), cx);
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

    pub fn attach_pointed(&mut self, it: Block, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.attached.push(attach(it));
        self.composer.focus(window, cx);
        cx.notify();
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
        let attached = attach_image(name, picture.format, picture.bytes.clone());
        self.composer.attached.push(attached);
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
                let _ = shell.update_in(cx, |shell, window, cx| {
                    shell.attach_files(paths, window, cx)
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
                if !shell.pasted(&selected, window, cx) {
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

pub fn attach(block: Block) -> Attached {
    let name = attached::name(&block);
    let picture = match &block {
        Block::Image {
            mime,
            data: Data::Base64(text),
            ..
        } => ImageFormat::from_mime_type(mime).zip(decode(text)),
        _ => None,
    };
    let picture = picture.map(|(format, bytes)| Image::from_bytes(format, bytes));
    Attached {
        name,
        block,
        picture: picture.map(std::sync::Arc::new),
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
    let failed = |why: &dyn std::fmt::Display| attached::failed(&name, &why.to_string());
    let about = std::fs::metadata(path).map_err(|error| failed(&error))?;
    if about.is_dir() {
        return Err(failed(&"it's a folder"));
    }
    attached::fits(&name, about.len())?;
    let bytes = std::fs::read(path).map_err(|error| failed(&error))?;
    Ok(attach(attached::block(&name, bytes)))
}
