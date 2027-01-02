use super::{draft_of, lists};
use crate::{
    draft_field::SendReady,
    overlays::{Kind, then},
    shell::{At, Shell},
    ui::sentence,
};
use gpui_kit::*;
use meh_client::tabs::Pane;
use meh_client::{
    agents::turning_on,
    attachments,
    client_state::FilledIn,
    compose,
    drafts::{Of, Written},
    outbox::why_cant_write_to,
    prompts, sign_ins,
};
use meh_link::{
    api::{StartThread, sign_ins::SignInTo},
    habitat::{self, HabitatRequirement},
    placement,
    shared::PromptSource,
};
use meh_proto::{
    extension::ExtensionMetadata,
    goal,
    id::{DeviceId, MessageId, ProjectId, QuestionId, ThreadId},
    thread::ThreadTarget,
};
use std::{path::PathBuf, time::Instant};

const LONG_PASTE: usize = 2_000;

impl Shell {
    pub fn send(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        if !self.hub.read(cx).may(meh_link::api::Scope::Operate) {
            return;
        }
        if self.talks_here(pane).is_some() {
            return self.stop_talking(cx);
        }
        if self.composer_in(pane).input.is_composing(cx) {
            return;
        }
        let of = draft_of(self.at_in(pane));
        if let Some(of) = &of {
            let generation = self.hub.read(cx).draft_generation(of);
            if self.speech(cx).read(cx).is_talking_in(of, generation) {
                return self.cant("Speech to text is still active in another window.", cx);
            }
            if self.hub.read(cx).is_arriving(of) {
                return self.cant("Still attaching a file. Try again in a moment.", cx);
            }
        }
        let hub = self.hub.clone();
        let text = match self.composer_in_mut(pane).input.prepare_send(
            of.as_ref(),
            &hub,
            lists::content,
            window,
            cx,
        ) {
            SendReady::Composing => return,
            SendReady::Refreshed => {
                cx.notify();
                return;
            }
            SendReady::Ready(text) => text,
        };
        if text.is_empty() && self.attached(pane, cx).is_empty() {
            return;
        }
        match self.at_in(pane) {
            At::Thread(thread) => self.reply(pane, thread, text, window, cx),
            At::New(Some(project)) => self.start_thread(project, text, window, cx),
            At::New(None) => self.open_picker(Kind::Projects, window, cx),
            _ => {}
        }
    }

    fn reply(
        &mut self,
        pane: Pane,
        thread: ThreadId,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.read(cx);
        let Some(listed) = hub.index.threads.get(&thread) else {
            return;
        };
        let target = listed.target;
        let asks = listed.summary.question.is_some();
        let artifact_origin = hub.drafts().artifact_origin(&Of::Thread(thread)).cloned();
        if let Some(origin) = artifact_origin {
            if !self.attached(pane, cx).is_empty() {
                return self.cant("Artifact messages can't include attachments.", cx);
            }
            if !self.can_write_to(thread, window, cx) {
                return;
            }
            let on_tab = pane == Pane::Main && self.is_split_expanded();
            let draft_origin = self
                .hub
                .read(cx)
                .drafts()
                .written(&Of::Thread(thread), &text, &[])
                .ok()
                .and_then(|written| written.origin);
            let Some(page) = self.page_in(pane) else {
                return;
            };
            let sent = page.update(cx, |page, cx| {
                page.with_board(cx, |conversation, board| {
                    conversation.write_artifact_message(
                        board,
                        thread,
                        origin,
                        text,
                        draft_origin,
                        !on_tab,
                    )
                })
            });
            if sent.is_some() {
                self.remember_project(target, cx);
                self.focus_composer(pane, window, cx);
                self.follow_draft(pane, window, cx);
            }
            return;
        }
        let is_goal = goal::is_command(&text) || self.names_a_command(pane, &text);
        let is_answer = asks
            && !is_goal
            && self.attached(pane, cx).is_empty()
            && self.explicit_reply_to(pane, cx).is_none();
        if is_answer {
            let Some(page) = self.page_in(pane) else {
                return;
            };
            let replied = page.update(cx, |page, cx| {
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
        let written = match self.written(pane, &Of::Thread(thread), &text, window, cx) {
            Ok(written) => written,
            Err(why) => return self.cant(sentence(&why), cx),
        };
        self.say_to(thread, written, cx);
        self.remember_project(target, cx);
        self.focus_composer(pane, window, cx);
        self.follow_draft(pane, window, cx);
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
        let kind = hub.index.thread_habitat(thread).unwrap_or_default();
        if !waits_on_the_gateway && !habitat::is_signed_in_on(&hub.index, kind, worker, profile) {
            if let Err(why) = habitat::validate_device_habitat(&hub.index, kind, worker) {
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
                    let why = format!("{place} was signed out. Your message is still here.");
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

    fn written(
        &self,
        pane: Pane,
        of: &Of,
        text: &str,
        window: &Window,
        cx: &App,
    ) -> Result<Written, String> {
        let drafts = self.hub.read(cx).drafts();
        let files: Vec<_> = drafts.attached(of).iter().map(|file| file.id).collect();
        let mut written = drafts.written(of, text, &files)?;
        if written.reply_to.is_none()
            && matches!(of, Of::Thread(_))
            && !self.names_a_command(pane, text)
        {
            written.reply_to = self.active_ambient_reply(pane, window, cx);
        }
        Ok(written)
    }

    pub fn say_to(
        &self,
        thread: ThreadId,
        written: Written,
        cx: &mut Context<Self>,
    ) -> Option<MessageId> {
        let pane = self.pane_of_thread(thread).unwrap_or(Pane::Main);
        let on_tab = pane == Pane::Main && self.is_split_expanded();
        self.page_in(pane)?.update(cx, |page, cx| {
            page.with_board(cx, |conversation, board| {
                if on_tab {
                    conversation.write_without_scrolling(board, thread, written)
                } else {
                    conversation.write(board, thread, written)
                }
            })
        })
    }

    pub(super) fn number_typed(&self, pane: Pane, cx: &App) -> Option<usize> {
        if !self.attached(pane, cx).is_empty() || self.explicit_reply_to(pane, cx).is_some() {
            return None;
        }
        let value = self.composer_in(pane).value(cx);
        let typed = Some(value.trim()).filter(|text| text.len() == 1)?;
        let number = typed.parse().ok()?;
        self.has_choice(pane, number, cx).then_some(number)
    }

    fn question(&self, pane: Pane, cx: &App) -> Option<QuestionId> {
        let At::Thread(thread) = self.at_in(pane) else {
            return None;
        };
        let page = self.page_in(pane)?;
        let listed = self.hub.read(cx).index.threads.get(&thread)?;
        listed.summary.question.filter(|_| page.read(cx).is_shown())
    }

    pub(super) fn has_choice(&self, pane: Pane, number: usize, cx: &App) -> bool {
        let (question, page) = (self.question(pane, cx), self.page_in(pane));
        let both = question.zip(page);
        both.is_some_and(|(question, page)| page.read(cx).choice(question, number).is_some())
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
                let words = "Your agents are still loading. Try again in a moment.";
                return self.cant(words, cx);
            }
            return self.add_profile(window, cx);
        };
        let Some(choice) = self.choice(Pane::Main, cx) else {
            return;
        };
        let Some(on) = self.composer.start.on.clone() else {
            return self.cant("Choose a device to run this on.", cx);
        };
        let index = &self.hub.read(cx).index;
        let wanted = (target, HabitatRequirement::DEFAULT);
        let signs_in_on = compose::signs_in_on(index, wanted, profile, &choice.model, &on);
        let signs_in_on = match signs_in_on {
            Ok(signs_in_on) => signs_in_on,
            Err(why) => return self.cant(why, cx),
        };
        let written = match self.written(Pane::Main, &Of::New, &text, window, cx) {
            Ok(written) => written,
            Err(why) => return self.cant(sentence(&why), cx),
        };
        let last = on.clone();
        let (prompt_source, artifact) = {
            let hub = self.hub.read(cx);
            let prompt_source = (!target.is_chat())
                .then(|| hub.drafts().prompt_source(&Of::New).cloned())
                .flatten();
            let artifact = hub.drafts().artifact_origin(&Of::New).cloned();
            (prompt_source, artifact)
        };
        if artifact.is_some() && !self.attached(Pane::Main, cx).is_empty() {
            return self.cant("Artifact messages can't include attachments.", cx);
        }
        let start = StartThread {
            id: ThreadId::made_at(meh_client::now_ms()),
            on,
            target,
            profile,
            choice,
            content: vec![],
            parent: None,
            sender: None,
            artifact,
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
        self.composer
            .input
            .load(text, 0..0, lists::content, window, cx);
        self.focus_composer(Pane::Main, window, cx);
        self.follow_draft(Pane::Main, window, cx);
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
        let typed = self.composer.value(cx);
        let text = prompts::put_in(&typed, self.composer.untouched.as_deref(), words);
        self.composer.untouched = (text == words).then(|| words.to_owned());
        self.write_on(Pane::Main, text, window, cx);
    }

    pub(crate) fn append_to_composer(
        &mut self,
        pane: Pane,
        name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let typed = self.composer_in(pane).value(cx);
        let next = crate::tab_drag::append_to_draft(&typed, name);
        self.write_on(pane, next, window, cx);
    }

    pub fn say_below(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = compose::below(&self.composer.value(cx), words);
        self.write_on(Pane::Main, text, window, cx);
    }

    pub fn set_goal(&mut self, thread: ThreadId, window: &mut Window, cx: &mut Context<Self>) {
        self.go_to_conversation(thread, window, cx);
        let pane = self.pane_of_thread(thread).unwrap_or(Pane::Main);
        let text = goal::to_command(&self.composer_in(pane).value(cx));
        self.write_on(pane, text, window, cx);
    }

    fn write_on(&mut self, pane: Pane, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let of = draft_of(self.at_in(pane));
        let hub = self.hub.clone();
        self.composer_in_mut(pane).input.set_text(
            text,
            of.as_ref(),
            &hub,
            lists::content,
            window,
            cx,
        );
        self.focus_composer(pane, window, cx);
        self.composer_changed(pane, cx);
    }

    pub(super) fn goes_on_after(
        &mut self,
        thread: ThreadId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let filled = self.hub.update(cx, |hub, cx| hub.continues(thread, cx));
        let Some(FilledIn { target, start, .. }) = filled else {
            return;
        };
        self.hub
            .update(cx, |hub, cx| hub.clear_prompt_source(&Of::New, cx));
        self.go(At::New(Some(target)), window, cx);
        self.start_with(|its| *its = start, window, cx);
    }

    fn attach<R>(&self, pane: Pane, reads: Vec<(String, R)>, cx: &mut Context<Self>)
    where
        R: FnOnce() -> Result<(String, Vec<u8>), String> + Send + 'static,
    {
        if let Some(of) = draft_of(self.at_in(pane)) {
            self.hub.update(cx, |hub, cx| hub.attach(of, reads, cx));
        }
    }

    pub(super) fn attach_files(&mut self, pane: Pane, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let reads = paths
            .into_iter()
            .map(|path| (file_name(&path), move || read_file(&path)));
        self.attach(pane, reads.collect(), cx);
    }

    pub(super) fn pasted(
        &mut self,
        pane: Pane,
        item: &ClipboardItem,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut taken = false;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    let name = format!("image.{}", image.format.extension());
                    let bytes = image.bytes.clone();
                    let label = name.clone();
                    self.attach(pane, vec![(label, move || Ok((name, bytes)))], cx);
                    taken = true;
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    self.attach_files(pane, paths.paths().to_vec(), cx);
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
                pane,
                vec![(attachments::PASTED.into(), move || {
                    Ok((attachments::PASTED.into(), text.into_bytes()))
                })],
                cx,
            );
            taken = true;
        }
        cx.notify();
        taken
    }

    pub fn attach_picture(
        &mut self,
        picture: &gpui_kit::Image,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = format!("screen.{}", picture.format.extension());
        let bytes = picture.bytes.clone();
        let label = name.clone();
        self.attach(Pane::Main, vec![(label, move || Ok((name, bytes)))], cx);
        self.focus_composer(Pane::Main, window, cx);
        cx.notify();
    }

    pub(super) fn choose_files(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) {
        let Some(of) = draft_of(self.at_in(pane)) else {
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
                        .map(|path| (file_name(&path), move || read_file(&path)))
                        .collect();
                    let is_same = draft_of(shell.at_in(pane)).as_ref() == Some(&of)
                        && shell.hub.read(cx).draft_generation(&of) == generation;
                    if is_same {
                        shell.hub.update(cx, |hub, cx| hub.attach(of, reads, cx));
                    } else {
                        shell.cant("The draft was closed before you chose the files.", cx);
                    }
                });
            }
        })
        .detach();
    }
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn read_file(path: &std::path::Path) -> Result<(String, Vec<u8>), String> {
    let name = file_name(path);
    let failed = |why: &dyn std::fmt::Display| attachments::failed(&name, &why.to_string());
    let about = std::fs::metadata(path).map_err(|error| failed(&error))?;
    if about.is_dir() {
        return Err(failed(&"it's a folder"));
    }
    attachments::fits(&name, about.len())?;
    let bytes = std::fs::read(path).map_err(|error| failed(&error))?;
    Ok((name, bytes))
}
