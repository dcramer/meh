//! Where you write. A new thread is only this (NT1), and what it will use is shown on
//! it instead of asked (NT2).

use crate::{
    look::look,
    names::{self, Named as _},
    over::Kind,
    over::then,
    shell::{At, Shell, agent_name, sentence},
    ui::{self, Weight, shortcut},
};
use base64::prelude::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{InputEvent, Textarea, TextareaState},
    *,
};
use meh_client::{
    compose::{self, Start},
    sidebar, words,
};
use meh_link::{
    api::{StartThread, ThreadCommand, WorkerCommand},
    place,
};
use meh_proto::{
    content::{Block, Data},
    event::ModelChoice,
    id::{DeviceId, ProfileId, ProjectId, ThreadId},
    profile::Model,
};
use std::{collections::BTreeSet, path::PathBuf};

/// More than this is a mistake, or belongs in the repository.
const MOST_BYTES: u64 = 20 * 1024 * 1024;

pub struct Attached {
    name: String,
    block: Block,
    picture: Option<std::sync::Arc<Image>>,
}

pub struct Composer {
    pub field: Entity<TextareaState>,
    placeholder: String,
    attached: Vec<Attached>,
    /// Where the next thread runs, and as whom. Fixed once it has started (NT3).
    pub start: Start,
    pub choice: Option<ModelChoice>,
    /// Sent, but not in the index yet.
    pub starting: Option<ThreadId>,
    asked: BTreeSet<(DeviceId, ProfileId)>,
}

impl Composer {
    pub fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let field = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 14)
                .submit_on_enter(true)
        });
        cx.subscribe_in(
            &field,
            window,
            |shell, field, event, window, cx| match event {
                InputEvent::Change => shell.composer_changed(cx),
                // The field only makes a new line of Shift+Enter by itself.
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
            starting: None,
            asked: BTreeSet::new(),
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Shell>) {
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }
}

/// Drafts stay on this device (GW7). A new thread's belongs to its project.
fn draft_key(at: At) -> Option<String> {
    match at {
        At::Thread(thread) => Some(thread.to_string()),
        At::New(project) => Some(format!("new:{project}")),
        _ => None,
    }
}

impl Shell {
    fn composer_changed(&mut self, cx: &mut Context<Self>) {
        let Some(key) = draft_key(self.at) else {
            return;
        };
        let text = self.composer.field.read(cx).value().to_string();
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

    /// Show the draft for wherever you just went.
    pub fn fill_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.attached.clear();
        self.composer.choice = None;
        let Some(key) = draft_key(self.at) else {
            return;
        };
        let hub = self.hub.read(cx);
        let draft = hub.prefs.drafts.get(&key).cloned().unwrap_or_default();
        if let At::New(project) = self.at {
            let last = hub.prefs.last_worker.get(&project).copied();
            self.composer.start = Start::usual(&hub.index, project, last);
        }
        self.composer.field.update(cx, |field, cx| {
            field.set_value(draft, window, cx);
        });
        self.ask_for_models(window, cx);
    }

    /// What typing here does now: it changes while you look, when a question comes.
    fn update_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let agent = self
            .profile(cx)
            .and_then(|id| index.state.profiles.get(&id))
            .map(|profile| agent_name(profile.harness));
        let summary = match self.at {
            At::Thread(thread) => index.threads.get(&thread).map(|listed| &listed.summary),
            _ => None,
        };
        let words = match (summary, agent) {
            (None, _) => "What should we work on?".to_owned(),
            (Some(summary), _) if summary.paused_until_ms.is_some() => {
                let until = summary.paused_until_ms.unwrap_or_default();
                format!("Reply, sent at {}", words::clock(until))
            }
            (Some(summary), Some(agent)) if summary.question.is_some() => format!("Answer {agent}"),
            (_, Some(agent)) => format!("Reply to {agent}"),
            _ => "Reply".to_owned(),
        };
        if self.composer.placeholder != words {
            self.composer.placeholder.clone_from(&words);
            self.composer.field.update(cx, |field, cx| {
                field.set_placeholder(words, window, cx);
            });
        }
    }

    pub fn complete_start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let At::New(project) = self.at else { return };
        let hub = self.hub.read(cx);
        let last = hub.prefs.last_worker.get(&project).copied();
        if self.composer.start.complete(&hub.index, project, last) {
            self.ask_for_models(window, cx);
        }
    }

    /// The computer this thread runs on, or would.
    pub fn worker(&self, cx: &App) -> Option<DeviceId> {
        match self.at {
            At::Thread(thread) => self
                .hub
                .read(cx)
                .index
                .threads
                .get(&thread)
                .map(|listed| listed.worker),
            At::New(project) => self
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
            At::New(_) => self.composer.choice.clone().or_else(|| {
                let profile = self.composer.start.profile?;
                Some(compose::choice(
                    &hub.index,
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

    /// The agent owns the list, so it's asked, once per profile and computer (MS1).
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
        let index = &self.hub.read(cx).index;
        let ready = index.workers.get(&worker).is_some_and(|info| info.online)
            && compose::is_signed_in(index, worker, profile);
        if !ready || !self.composer.asked.insert((worker, profile)) {
            return;
        }
        let asked = link.ask_worker::<Vec<Model>>(worker, WorkerCommand::Models { profile });
        self.ask_either(
            asked,
            window,
            cx,
            move |shell, models, _, cx| match models {
                Ok(models) => {
                    shell.know_models(profile, models, cx);
                }
                // The picker can do without until the next try.
                Err(_) => drop(shell.composer.asked.remove(&(worker, profile))),
            },
        );
    }

    pub fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.field.read(cx).value().trim().to_owned();
        if text.is_empty() && self.composer.attached.is_empty() {
            return;
        }
        match self.at {
            At::Thread(thread) => self.reply(thread, text, window, cx),
            At::New(project) => self.start_thread(project, text, window, cx),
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
        // Never queued: it's refused, and your draft stays (GW5).
        if let Some(words) = hub.cut_off() {
            return self.toast(words, None, cx);
        }
        if !sidebar::is_online(&hub.index, listed) {
            let name = hub.device_name(listed.worker);
            return self.toast(
                format!("{name} is offline. Your message stays here until you send it."),
                None,
                cx,
            );
        }
        // An answer to what it asked. The page checks it isn't a password first (NY2).
        if listed.summary.question.is_some() && self.composer.attached.is_empty() {
            if let Some(page) = &self.page {
                page.read(cx).reply(&text);
            }
            return self.clear_composer(window, cx);
        }
        // The same when nobody is signed in, which only you can change.
        let (worker, profile) = (listed.worker, listed.summary.profile);
        if !compose::is_signed_in(&hub.index, worker, profile) {
            let Some(shared) = hub.index.state.profiles.get(&profile) else {
                let words = "This thread's profile was removed, so it can't take new messages.";
                return self.toast(words, None, cx);
            };
            let place = if shared.account.is_shared() {
                "Your gateway".to_owned()
            } else {
                hub.device_name(worker)
            };
            return self.confirm(
                format!("Sign in to {}?", shared.name),
                format!("{place} isn't signed in to it any more. Your message stays here."),
                "Sign in",
                then(move |shell, window, cx| shell.sign_in_to(profile, window, cx)),
                window,
                cx,
            );
        }
        let content = self.content(&text);
        let Some(link) = self.link(cx) else { return };
        let sent = link.tell_thread(thread, ThreadCommand::Send { content });
        if let Some(page) = &self.page {
            page.read(cx).latest();
        }
        self.clear_composer(window, cx);
        self.ask_either(sent, window, cx, move |shell, answer, window, cx| {
            if let Err(error) = answer {
                shell.toast(sentence(&error), None, cx);
                shell.put_back(At::Thread(thread), text, window, cx);
            }
        });
    }

    /// A number picks a choice, as long as you haven't begun a reply of your own (NY2).
    fn choose_answer(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let At::Thread(thread) = self.at else { return };
        let empty =
            self.composer.field.read(cx).value().is_empty() && self.composer.attached.is_empty();
        if !empty || event.is_held || event.keystroke.modifiers.modified() {
            return;
        }
        let Ok(number) = event.keystroke.key.parse() else {
            return;
        };
        let question = self
            .hub
            .read(cx)
            .index
            .threads
            .get(&thread)
            .and_then(|listed| listed.summary.question);
        let (Some(question), Some(page)) = (question, &self.page) else {
            return;
        };
        if let Some(choice) = page.read(cx).choice(question, number) {
            page.read(cx).reply(&choice);
            cx.stop_propagation();
        }
    }

    fn start_thread(
        &mut self,
        project: ProjectId,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(words) = self.hub.read(cx).cut_off() {
            return self.toast(words, None, cx);
        }
        let (Some(link), Some(choice)) = (self.link(cx), self.choice(cx)) else {
            return;
        };
        let Some(on) = self.composer.start.on.clone() else {
            return self.toast("Choose a computer to run this on.", None, cx);
        };
        let Some(profile) = self.composer.start.profile else {
            return self.add_profile(window, cx);
        };
        // The gateway picks. Asking here first keeps your message in place (WR4).
        let worker = match place::pick(&self.hub.read(cx).index, project, profile, &on) {
            Ok(worker) => worker,
            Err(why) => return self.toast(sentence(&why.to_string()), None, cx),
        };
        let id = ThreadId::new(meh_client::now_ms());
        let start = StartThread {
            id,
            on,
            project,
            profile,
            choice,
            content: self.content(&text),
            parent: None,
            title: None,
        };
        self.composer.starting = Some(id);
        self.hub.update(cx, |hub, cx| {
            hub.remember(cx, |prefs| {
                prefs.last_worker.insert(project, worker);
            });
        });
        self.clear_composer(window, cx);
        let asked = link.start_thread(start);
        self.ask_either(
            asked,
            window,
            cx,
            move |shell, answer, window, cx| match answer {
                Ok(thread) => {
                    if shell.at == At::New(project) {
                        let row = format!("new-{project}");
                        shell.places.became(&row, thread.to_string());
                        shell.go(At::Thread(thread), window, cx);
                    }
                }
                Err(error) => {
                    shell.composer.starting = None;
                    shell.toast(sentence(&error), None, cx);
                    shell.put_back(At::New(project), text, window, cx);
                }
            },
        );
    }

    fn content(&mut self, text: &str) -> Vec<Block> {
        let mut content: Vec<_> = self
            .composer
            .attached
            .drain(..)
            .map(|attached| attached.block)
            .collect();
        if !text.is_empty() {
            content.push(Block::text(text));
        }
        content
    }

    fn clear_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .field
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.composer_changed(cx);
    }

    /// It wasn't sent, so it isn't lost.
    fn put_back(&mut self, at: At, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.at == at && self.composer.field.read(cx).value().is_empty() {
            self.composer
                .field
                .update(cx, |field, cx| field.set_value(text, window, cx));
            self.composer_changed(cx);
        } else if let Some(key) = draft_key(at) {
            self.hub.update(cx, |hub, cx| {
                hub.remember(cx, |prefs| {
                    prefs.drafts.entry(key).or_insert(text);
                });
            });
        }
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
                    Err(error) => shell.toast(sentence(&error), None, cx),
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

    /// The conversation's own margins, so everything above the composer starts at its edge.
    pub fn margin(&self) -> Pixels {
        if self.room.get() <= px(520.) {
            px(16.)
        } else {
            px(24.)
        }
    }

    pub fn render_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        self.ask_for_models(window, cx);
        self.update_placeholder(window, cx);
        let hub = self.hub.read(cx);
        let running = match self.at {
            At::Thread(thread) => hub
                .index
                .threads
                .get(&thread)
                .filter(|l| l.summary.running)
                .map(|_| thread),
            _ => None,
        };
        let empty = self.composer.field.read(cx).value().trim().is_empty()
            && self.composer.attached.is_empty();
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
        let notice = match self.at {
            At::New(project) => compose::notice(&hub.index, project, &self.composer.start),
            _ => None,
        };
        let focused = self
            .composer
            .field
            .focus_handle(cx)
            .contains_focused(window, cx);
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
            .rounded(px(7.))
            .bg(if empty { look.raise_3 } else { look.text })
            .when(!empty, |button| button.cursor_pointer())
            .children(names::off(empty))
            .child(ui::icon("arrow-up").text_color(if empty { look.faint } else { look.ink }))
            .on_click(cx.listener(|shell, _, window, cx| shell.send(window, cx)));
        let attach = ui::icon_button("attach", "paperclip", "Attach files", &self.holes, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.choose_files(window, cx)));
        let stop = running.map(|thread| {
            ui::button("stop", "Stop", Weight::Quiet, cx)
                .text_color(look.quiet)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.tell(thread, ThreadCommand::Interrupt, cx)
                }))
        });
        // The buttons matter more than being told about the shortcut.
        let room = self.chips.get().size.width >= px(560.);
        let hint = Some(format!("{} for a new line", shortcut("Enter")))
            .filter(|_| running.is_none() && room);
        let place = self.chips.clone();
        let margin = self.margin();
        let chips = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                canvas(move |bounds, _, _| place.set(bounds), |_, (), _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .items_center()
                    .gap(px(4.))
                    .children(self.render_chips(cx)),
            )
            .children(hint.map(|hint| {
                div()
                    .flex_none()
                    .pr(px(6.))
                    .text_size(px(12.))
                    .text_color(look.faint)
                    .child(hint)
            }))
            .children(stop)
            .child(attach)
            .child(send);
        let box_ = div()
            .id("composer")
            .capture_key_down(cx.listener(|shell, event, _, cx| shell.choose_answer(event, cx)))
            .flex()
            .flex_col()
            .gap(px(10.))
            .w_full()
            .max_w(px(700.))
            .rounded(px(12.))
            .border_1()
            .border_color(if focused { look.line } else { look.raise })
            .bg(look.raise)
            .p(px(10.))
            .children(self.render_attached(cx))
            .child(
                div()
                    .mx(px(-5.))
                    .text_size(px(15.))
                    .line_height(px(23.))
                    .child(field)
                    .children(names::spot("Message")),
            )
            .child(chips)
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(look.raise_3))
            .on_drop(cx.listener(|shell, paths: &ExternalPaths, window, cx| {
                shell.attach_files(paths.paths().to_vec(), window, cx);
            }));
        div()
            .flex()
            .flex_none()
            .flex_col()
            .items_center()
            .w_full()
            .px(margin)
            .pb(margin.min(px(18.)))
            .pt(px(4.))
            .children(notice.map(|words| {
                div()
                    .w_full()
                    .max_w(px(700.))
                    .px(px(12.))
                    .pb(px(8.))
                    .text_size(px(13.))
                    .text_color(look.quiet)
                    .child(words)
            }))
            .child(box_)
            .into_any_element()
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
                    .text_size(px(12.5))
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

    /// Where it runs, whose account, and which model. The ones with an arrow can still
    /// change.
    fn render_chips(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let mut chips = vec![];
        let started = matches!(self.at, At::Thread(_));
        let small = |name| {
            ui::icon(name)
                .size(px(13.))
                .text_color(look.quiet)
                .into_any_element()
        };
        let fixed = |lead: AnyElement, words: String| {
            div()
                .flex()
                .flex_shrink(0.2)
                .min_w(px(40.))
                .items_center()
                .gap(px(7.))
                .h(px(28.))
                .px(px(6.))
                .text_size(px(13.))
                .text_color(look.quiet)
                .child(lead)
                .child(div().min_w_0().truncate().child(words))
                .into_any_element()
        };
        // The computer's name is the first to go when there's little room.
        let narrow = self.room.get() <= px(520.);
        if started {
            let name = self.worker_name(cx);
            chips.extend(name.map(|name| {
                if narrow {
                    div()
                        .id("runs-on-here")
                        .flex_none()
                        .px(px(6.))
                        .tooltip(ui::tip(format!("Runs on {name}"), &self.holes))
                        .child(small("monitor"))
                        .into_any_element()
                } else {
                    fixed(small("monitor"), name)
                }
            }));
        } else if let (At::New(project), Some(on)) = (self.at, &self.composer.start.on)
            && compose::has_choice_of_computer(&hub.index, project)
        {
            let name = compose::where_name(&hub.index, on);
            let words = if narrow { String::new() } else { name.clone() };
            chips.push(
                ui::select("where", Some(small("monitor")), words, &self.spots, cx)
                    .named(name.clone())
                    .when(narrow, |chip| {
                        chip.tooltip(ui::tip(format!("Runs on {name}"), &self.holes))
                    })
                    .flex_shrink(1.)
                    .min_w(px(48.))
                    .on_click(cx.listener(|shell, _, window, cx| {
                        shell.show_list(Kind::Computers, None, window, cx)
                    }))
                    .into_any_element(),
            );
        }
        let profile = self
            .profile(cx)
            .and_then(|id| hub.index.state.profiles.get(&id));
        let tile = profile.map(|profile| ui::tile(profile.harness, &look).into_any_element());
        let name = profile.map(|profile| profile.name.clone());
        match (tile, name) {
            (Some(tile), Some(name)) if started => chips.push(fixed(tile, name)),
            (None, _) if started => {}
            (tile, name) => {
                let words = name.unwrap_or_else(|| "Sign in to an agent".into());
                chips.push(
                    ui::select("profile", tile, words, &self.spots, cx)
                        // The model can do with less: its name starts with what matters.
                        .flex_shrink(0.2)
                        .min_w(px(48.))
                        .on_click(cx.listener(|shell, _, window, cx| {
                            let search = shell.search_profiles(cx);
                            shell.show_list(Kind::Profiles, Some(search.into()), window, cx);
                        }))
                        .into_any_element(),
                );
            }
        }
        if let (Some(choice), Some(id)) = (self.choice(cx), self.profile(cx)) {
            let words = words::choice(&choice, self.models_of(id));
            chips.push(
                ui::select("model", None, words, &self.spots, cx)
                    .flex_shrink(1.)
                    .min_w(px(48.))
                    .on_click(cx.listener(|shell, _, window, cx| {
                        shell.show_list(Kind::Models, None, window, cx)
                    }))
                    .into_any_element(),
            );
        }
        chips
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
            "it's {}, and the most is 20 MB",
            words::bytes(size.len())
        )));
    }
    let bytes = std::fs::read(path).map_err(|e| failed(e.to_string()))?;
    let ending = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    // The kinds agents can look at. The rest go as files.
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
