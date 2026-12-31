use crate::{
    app_state::AppState,
    cards::CardEvent,
    panel::{
        layout::{CardFrame, CardHost},
        reply_menu,
    },
    theme::look,
    ui::{
        self, Weight,
        segments::{segment, segments},
    },
    ui_inspector,
};
use gpui_kit::{
    base::{ElementExt as _, SelectableText, TextSelectionHandle},
    component::{
        input::{InputEvent, Textarea, TextareaState},
        text::TextViewState,
    },
    prelude::FluentBuilder as _,
    *,
};
use meh_client::{
    actions::{Act, NotDone},
    query::{Fresh, LiveQuery, Shows},
    spaces::{
        AGENT_IS_WORKING, BRIEF_HINT, Document, Edited, MEMORY_FILE, Memory,
        why_brief_cant_be_saved, why_memory_cant_be_saved,
    },
};
use meh_link::api::{
    ErrorCode,
    spaces::{GetSpaceBrief, GetSpaceMemory, PutSpaceBrief, PutSpaceMemory},
};
use meh_proto::id::{SpaceId, ThreadId};

const SAVE_FIRST: &str = "Save to see your changes here.";
const CHANGED_MEANWHILE: &str = "It changed since you began.";
const SHOWING_THEIRS: &str = "Their version. Your draft is still kept.";

pub(super) fn query_note(is: Fresh) -> Option<String> {
    match is {
        Fresh::AsOf(when) => Some(format!("{when}.")),
        Fresh::Failed(why) => Some(why),
        Fresh::Now | Fresh::Coming => None,
    }
}

#[derive(Clone, PartialEq)]
struct Saved {
    hash: String,
    text: String,
    preview: String,
}

enum Stands {
    Loading {
        is_slow: bool,
    },
    Not {
        why: String,
    },
    ReadOnly {
        saved: Saved,
        says: String,
    },
    Editable {
        saved: Saved,
        says: Option<String>,
        is_held: bool,
    },
}

impl Stands {
    fn saved(&self) -> Option<&Saved> {
        match self {
            Self::ReadOnly { saved, .. } | Self::Editable { saved, .. } => Some(saved),
            Self::Loading { .. } | Self::Not { .. } => None,
        }
    }

    fn can_edit(&self) -> bool {
        matches!(self, Self::Editable { .. })
    }
}

struct ParsedMarkdown {
    shows_preview: bool,
    hash: String,
    text: String,
    view: Entity<TextViewState>,
    _watching: Subscription,
}

pub(super) struct DocumentView {
    is: Document,
    thread: ThreadId,
    space: SpaceId,
    hub: Entity<AppState>,
    field: Entity<TextareaState>,
    brief: Option<LiveQuery<GetSpaceBrief>>,
    memory: Option<LiveQuery<GetSpaceMemory>>,
    stands: Stands,
    edited: Option<Edited>,
    in_field: String,
    in_field_hash: Option<String>,
    saving: Option<Edited>,
    editing: bool,
    wants_focus: bool,
    shows_preview: bool,
    inspecting_theirs: bool,
    parsed: Option<ParsedMarkdown>,
    theirs_selection: Option<(String, TextSelectionHandle, Subscription)>,
    trouble: Option<String>,
    scroll: ScrollHandle,
    theirs_scroll: ScrollHandle,
}

impl EventEmitter<CardEvent> for DocumentView {}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum OpenMode {
    View,
    Edit,
    Preview,
}

impl DocumentView {
    pub(super) fn new(
        is: Document,
        thread: ThreadId,
        space: SpaceId,
        mode: OpenMode,
        hub: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hint = match is {
            Document::Brief => BRIEF_HINT,
            Document::Memory => "What its agent should remember.",
        };
        let field = cx.new(|cx| TextareaState::new(window, cx).placeholder(hint));
        cx.subscribe_in(&field, window, |view, _, event, window, cx| match event {
            InputEvent::Change => view.typed(cx),
            InputEvent::PressEnter {
                secondary: true, ..
            } => view.saves(window, cx),
            _ => {}
        })
        .detach();
        cx.observe(&hub, |_, _, cx| cx.notify()).detach();
        let draft = hub.read(cx).board.drafts().text(&is.draft(thread));
        let edited = Edited::read(draft);
        let edit = mode == OpenMode::Edit;
        let editing = edit || edited.is_some();
        let shows_preview = is == Document::Brief && mode == OpenMode::Preview;
        Self {
            is,
            thread,
            space,
            hub,
            field,
            brief: None,
            memory: None,
            stands: Stands::Loading { is_slow: false },
            edited,
            in_field: String::new(),
            in_field_hash: None,
            saving: None,
            editing,
            wants_focus: edit,
            shows_preview,
            inspecting_theirs: false,
            parsed: None,
            theirs_selection: None,
            trouble: None,
            scroll: ScrollHandle::new(),
            theirs_scroll: ScrollHandle::new(),
        }
    }

    fn is_saving(&self) -> bool {
        self.saving.is_some()
    }

    pub(super) fn file_name(&self) -> &'static str {
        match (self.is, self.shows_preview) {
            (Document::Brief, true) => "AGENTS.md",
            (Document::Brief, false) => "BRIEF.md",
            (Document::Memory, _) => MEMORY_FILE,
        }
    }

    pub(super) fn has_content(&self) -> bool {
        let Some(saved) = self.stands.saved() else {
            return false;
        };
        let source = match self.shows_preview {
            true => &saved.preview,
            false => &saved.text,
        };
        !source.trim().is_empty()
    }

    pub(super) fn set_preview(&mut self, preview: bool, cx: &mut Context<Self>) {
        if self.is != Document::Brief {
            return;
        }
        self.shows_preview = preview;
        if preview {
            self.inspecting_theirs = false;
        }
        self.sync_markdown(cx);
        cx.notify();
    }

    pub(super) fn set_editing(&mut self, edit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if edit {
            self.start_editing(window, cx);
        } else if self.edited.is_none() {
            self.editing = false;
            self.shows_preview = false;
            self.inspecting_theirs = false;
            self.wants_focus = false;
            cx.notify();
        }
    }

    fn start_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editing = true;
        self.shows_preview = false;
        self.inspecting_theirs = false;
        self.trouble = None;
        if self.stands.can_edit() {
            self.wants_focus = false;
            self.field.update(cx, |field, cx| field.focus(window, cx));
        } else {
            self.wants_focus = true;
        }
        cx.notify();
    }

    fn cancel_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_saving() {
            return;
        }
        self.inspecting_theirs = false;
        self.trouble = None;
        if self.edited.is_some() {
            self.follows_draft(None, cx);
        }
        if let Some(saved) = self.stands.saved()
            && self.in_field != saved.text
        {
            self.in_field = saved.text.clone();
            let text = saved.text.clone();
            self.field
                .update(cx, |field, cx| field.set_value(text, window, cx));
        }
        self.editing = false;
        self.wants_focus = false;
        cx.notify();
    }

    fn shows_markdown(&self) -> bool {
        self.shows_preview || !self.editing || !self.stands.can_edit()
    }

    fn sync_markdown(&mut self, cx: &mut Context<Self>) {
        if !self.shows_markdown() {
            return;
        }
        let Some(saved) = self.stands.saved() else {
            return;
        };
        let shows_preview = self.shows_preview;
        let source = match shows_preview {
            true => &saved.preview,
            false => &saved.text,
        };
        if source.trim().is_empty() {
            self.parsed = None;
            return;
        }
        let hash = &saved.hash;
        if let Some(parsed) = &mut self.parsed
            && parsed.shows_preview == shows_preview
        {
            if parsed.hash == *hash && parsed.text == *source {
                return;
            }
            parsed.hash = hash.clone();
            parsed.text = source.clone();
            let text = source.clone();
            parsed
                .view
                .update(cx, |state, cx| state.set_text(&text, cx));
            return;
        }
        let view = cx.new(|cx| TextViewState::markdown(source, cx));
        let watching = cx.observe(&view, |_, _, cx| cx.notify());
        self.parsed = Some(ParsedMarkdown {
            shows_preview,
            hash: hash.clone(),
            text: source.clone(),
            view,
            _watching: watching,
        });
    }

    pub(super) fn shown(&mut self, cx: &mut Context<Self>) {
        let (board, space) = (&self.hub.read(cx).board, self.space);
        match self.is {
            Document::Brief => self.brief = Some(board.shows(GetSpaceBrief { space })),
            Document::Memory => self.memory = Some(board.shows(GetSpaceMemory { space })),
        }
        cx.notify();
    }

    pub(super) fn hidden(&mut self) {
        (self.brief, self.memory) = (None, None);
    }

    pub(super) fn asks_again(&self) {
        if let Some(brief) = &self.brief {
            brief.asks_again();
        }
        if let Some(memory) = &self.memory {
            memory.asks_again();
        }
    }

    fn brief_stands(&self) -> Option<Stands> {
        let now = self.brief.as_ref()?.now();
        Some(match &now {
            Shows::Here { answer, .. } => Stands::Editable {
                saved: Saved {
                    hash: answer.content_hash.clone(),
                    text: answer.text.clone(),
                    preview: answer.rendered_preview.clone(),
                },
                says: query_note(now.is()),
                is_held: false,
            },
            Shows::Before { is_slow, .. } | Shows::NotYet { is_slow } => {
                Stands::Loading { is_slow: *is_slow }
            }
            Shows::Not { why } => Stands::Not { why: why.clone() },
        })
    }

    fn memory_stands(&self, cx: &App) -> Option<Stands> {
        let live = self.memory.as_ref()?;
        let index = &self.hub.read(cx).index;
        let saved = |hash: &str, text: &str| Saved {
            hash: hash.to_owned(),
            text: text.to_owned(),
            preview: String::new(),
        };
        Some(match Memory::now(index, live) {
            Memory::NotYet { is_slow } => Stands::Loading { is_slow },
            Memory::Not { why } | Memory::Unknown { why } => Stands::Not { why },
            Memory::Snapshot { memory, says } => Stands::ReadOnly {
                saved: saved(&memory.content_hash, &memory.text),
                says,
            },
            Memory::Live { memory, is_held } => Stands::Editable {
                saved: saved(&memory.content_hash, &memory.text),
                says: is_held.then(|| AGENT_IS_WORKING.to_owned()),
                is_held,
            },
        })
    }

    fn follows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = match self.is {
            Document::Brief => self.brief_stands(),
            Document::Memory => self.memory_stands(cx),
        };
        let Some(now) = now else { return };
        self.stands = now;
        let Some(saved) = self.stands.saved() else {
            return;
        };
        let edited = self.edited.as_ref().filter(|_| self.stands.can_edit());
        let (text, hash) = match edited {
            Some(edited) => (&edited.text, &edited.base_hash),
            None => (&saved.text, &saved.hash),
        };
        if !self.field.read(cx).is_composing() {
            if *text != self.in_field {
                self.in_field = text.clone();
                let text = text.clone();
                self.field
                    .update(cx, |field, cx| field.set_value(text, window, cx));
            }
            self.in_field_hash = Some(hash.clone());
        }
        if !self.is_behind() {
            self.inspecting_theirs = false;
            self.theirs_selection = None;
        }
        self.sync_markdown(cx);
        if self.wants_focus
            && self.editing
            && !self.shows_preview
            && !self.inspecting_theirs
            && self.stands.can_edit()
        {
            self.wants_focus = false;
            self.field.update(cx, |field, cx| field.focus(window, cx));
        }
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        let text = self.field.read(cx).value().to_string();
        let Some(saved) = self.stands.saved().filter(|_| self.stands.can_edit()) else {
            return;
        };
        let base_hash = match &self.edited {
            Some(edited) => edited.base_hash.clone(),
            None => self
                .in_field_hash
                .clone()
                .unwrap_or_else(|| saved.hash.clone()),
        };
        let is_as_saved = self.saving.is_none() && text == saved.text;
        self.in_field.clone_from(&text);
        self.trouble = None;
        let edited = (!is_as_saved).then_some(Edited { base_hash, text });
        match edited {
            Some(edited) => self.replaces_draft(edited, cx),
            None => self.follows_draft(None, cx),
        }
    }

    fn replaces_draft(&mut self, edited: Edited, cx: &mut Context<Self>) {
        let (of, draft) = (self.is.draft(self.thread), edited.as_draft());
        self.edited = Some(edited);
        self.hub.update(cx, |hub, cx| hub.types(&of, &draft, cx));
        cx.notify();
    }

    fn follows_draft(&mut self, edited: Option<Edited>, cx: &mut Context<Self>) {
        let of = self.is.draft(self.thread);
        let as_draft = |it: Option<Edited>| it.map(|it| it.as_draft()).unwrap_or_default();
        let draft = as_draft(edited.clone());
        let before = as_draft(std::mem::replace(&mut self.edited, edited));
        self.hub.update(cx, |hub, cx| {
            if hub.board.drafts().text(&of) == before {
                hub.types(&of, &draft, cx);
            }
        });
        cx.notify();
    }

    fn keeps_mine(&mut self, cx: &mut Context<Self>) {
        let Some(hash) = self.stands.saved().map(|saved| saved.hash.clone()) else {
            return;
        };
        self.inspecting_theirs = false;
        self.theirs_selection = None;
        if let Some(edited) = self.edited.clone() {
            self.trouble = None;
            let edited = Edited {
                base_hash: hash,
                ..edited
            };
            self.replaces_draft(edited, cx);
        }
    }

    fn inspect_theirs(&mut self, cx: &mut Context<Self>) {
        if !self.is_behind() {
            return;
        }
        self.inspecting_theirs = true;
        self.theirs_scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn back_to_yours(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.inspecting_theirs = false;
        self.theirs_selection = None;
        if self.stands.can_edit() {
            self.field.update(cx, |field, cx| field.focus(window, cx));
        }
        cx.notify();
    }

    fn take_theirs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.inspecting_theirs = false;
        self.theirs_selection = None;
        self.trouble = None;
        self.follows_draft(None, cx);
        if let Some(saved) = self.stands.saved() {
            self.in_field = saved.text.clone();
            self.in_field_hash = Some(saved.hash.clone());
            let text = saved.text.clone();
            self.field
                .update(cx, |field, cx| field.set_value(text, window, cx));
        }
        cx.notify();
    }

    fn why_not_saved(&self) -> Option<&'static str> {
        let text = &self.edited.as_ref()?.text;
        match self.is {
            Document::Brief => why_brief_cant_be_saved(text),
            Document::Memory => why_memory_cant_be_saved(text),
        }
    }

    fn is_behind(&self) -> bool {
        let saved = self.stands.saved();
        let edited = self.edited.as_ref();
        saved
            .zip(edited)
            .is_some_and(|(saved, edited)| self.stands.can_edit() && edited.is_behind(&saved.hash))
    }

    fn can_save(&self) -> bool {
        let is_open = matches!(self.stands, Stands::Editable { is_held: false, .. });
        is_open && self.edited.is_some() && !self.is_saving() && !self.is_behind()
    }

    fn saves(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_save() || self.field.read(cx).is_composing() {
            return;
        }
        if let Some(why) = self.why_not_saved() {
            self.trouble = Some(why.to_owned());
            return cx.notify();
        }
        let Some(Edited { base_hash, text }) = self.edited.clone() else {
            return;
        };
        let (space, expected_hash) = (self.space, base_hash);
        match self.is {
            Document::Brief => {
                let puts = PutSpaceBrief {
                    space,
                    text,
                    expected_hash,
                };
                let saved = |its: &<PutSpaceBrief as Act>::Answer| Saved {
                    hash: its.content_hash.clone(),
                    text: its.text.clone(),
                    preview: its.rendered_preview.clone(),
                };
                self.puts(puts, saved, window, cx);
            }
            Document::Memory => {
                let puts = PutSpaceMemory {
                    space,
                    text,
                    expected_hash,
                };
                let saved = |its: &<PutSpaceMemory as Act>::Answer| Saved {
                    hash: its.content_hash.clone(),
                    text: its.text.clone(),
                    preview: String::new(),
                };
                self.puts(puts, saved, window, cx);
            }
        }
    }

    fn puts<A: Act>(
        &mut self,
        act: A,
        saved: impl Fn(&A::Answer) -> Saved + 'static,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let sent = self.edited.clone();
        self.saving = sent.clone();
        self.trouble = None;
        let doing = self.hub.update(cx, |hub, cx| hub.does(act, cx));
        cx.spawn_in(window, async move |view, cx| {
            let ended = doing.ended().await;
            let ended = ended.map(|ended| ended.map(|its| saved(&its)));
            let heard = view.update(cx, |view, cx| view.put(sent, ended, cx));
            if heard.is_ok() {
                doing.is_heard();
            }
        })
        .detach();
        cx.notify();
    }

    fn put(
        &mut self,
        sent: Option<Edited>,
        ended: Option<Result<Saved, NotDone>>,
        cx: &mut Context<Self>,
    ) {
        self.saving = None;
        match ended {
            Some(Ok(saved)) => {
                let since = self.edited.clone().filter(|now| {
                    sent.as_ref().is_none_or(|sent| now.text != sent.text) && now.text != saved.text
                });
                let since = since.map(|now| Edited {
                    base_hash: saved.hash.clone(),
                    ..now
                });
                let saved_clean = since.is_none();
                self.follows_draft(since, cx);
                if saved_clean {
                    self.editing = false;
                    self.wants_focus = false;
                }
                if let Stands::Editable { saved: current, .. } = &mut self.stands {
                    *current = saved;
                }
                self.sync_markdown(cx);
            }
            Some(Err(why)) => {
                if self.edited.as_ref().is_some_and(|edited| {
                    self.stands.saved().is_some_and(|saved| {
                        edited.text == saved.text && !edited.is_behind(&saved.hash)
                    })
                }) {
                    self.follows_draft(None, cx);
                }
                if why.code == Some(ErrorCode::MovedOn) {
                    self.asks_again();
                } else {
                    self.trouble = Some(why.words());
                }
            }
            None => {
                if self.edited.as_ref().is_some_and(|edited| {
                    self.stands.saved().is_some_and(|saved| {
                        edited.text == saved.text && !edited.is_behind(&saved.hash)
                    })
                }) {
                    self.follows_draft(None, cx);
                }
            }
        }
        cx.notify();
    }

    fn render_segments(&self, cx: &mut Context<Self>) -> Option<Div> {
        let choice =
            |id: &'static str, words: &'static str, is_preview: bool, cx: &mut Context<Self>| {
                segment(id, words, self.shows_preview == is_preview, cx).on_click(cx.listener(
                    move |view, _, _, cx| {
                        view.shows_preview = is_preview;
                        if is_preview {
                            view.inspecting_theirs = false;
                        }
                        view.sync_markdown(cx);
                        cx.notify();
                    },
                ))
            };
        (self.is == Document::Brief).then(|| {
            let choices = [
                choice("brief-yours", "Yours", false, cx),
                choice("brief-rendered", "AGENTS.md", true, cx),
            ];
            segments(choices, cx)
        })
    }

    fn status_note(&self) -> Option<String> {
        if self.shows_preview && self.edited.is_some() {
            return Some(SAVE_FIRST.to_owned());
        }
        match &self.stands {
            Stands::ReadOnly { says, .. } => Some(says.clone()),
            Stands::Editable { says, is_held, .. } => match self.is {
                Document::Brief => says.clone(),
                Document::Memory => {
                    (self.editing && !self.shows_preview && *is_held).then(|| says.clone())?
                }
            },
            Stands::Loading { .. } | Stands::Not { .. } => None,
        }
    }

    fn render_top(&self, cx: &mut Context<Self>) -> AnyElement {
        let name =
            (self.is == Document::Memory).then(|| ui::quiet(MEMORY_FILE, cx).flex_1().min_w_0());
        let controls = if !self.stands.can_edit() {
            None
        } else if self.shows_preview || !self.editing {
            let edit = ui::button("edit-document", "Edit", Weight::Plain, cx)
                .on_click(cx.listener(|view, _, window, cx| view.start_editing(window, cx)));
            Some(edit.into_any_element())
        } else if self.edited.is_some() {
            let can_save = self.can_save();
            let is_saving = self.is_saving();
            let cancel = ui::button("cancel-document", "Cancel", Weight::Quiet, cx)
                .when(is_saving, |button| button.opacity(0.5))
                .on_click(cx.listener(|view, _, window, cx| view.cancel_editing(window, cx)));
            let save = ui::button("save-document", "Save", Weight::Main, cx)
                .children(ui_inspector::off(!can_save))
                .children(ui::working(is_saving, Weight::Main, cx))
                .when(!can_save, |button| button.opacity(0.5))
                .on_click(cx.listener(|view, _, window, cx| view.saves(window, cx)));
            Some(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .child(cancel)
                    .child(save)
                    .into_any_element(),
            )
        } else {
            let done = ui::button("done-document", "Done", Weight::Plain, cx)
                .on_click(cx.listener(|view, _, window, cx| view.cancel_editing(window, cx)));
            Some(done.into_any_element())
        };
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x(px(10.))
            .gap_y(px(6.))
            .min_h(px(30.))
            .children(self.render_segments(cx))
            .children(name)
            .children(controls)
            .into_any_element()
    }

    fn render_behind(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.is_behind() && self.editing && !self.shows_preview && !self.is_saving()).then(|| {
            if self.inspecting_theirs {
                let back = ui::button("back-to-yours", "Back to yours", Weight::Plain, cx)
                    .on_click(cx.listener(|view, _, window, cx| view.back_to_yours(window, cx)));
                let replace = ui::button("replace-yours", "Replace yours", Weight::Plain, cx)
                    .on_click(cx.listener(|view, _, window, cx| view.take_theirs(window, cx)));
                return div()
                    .flex()
                    .flex_none()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().child(SHOWING_THEIRS))
                    .child(back)
                    .child(replace)
                    .into_any_element();
            }
            let theirs = ui::button("show-theirs", "Show theirs", Weight::Plain, cx)
                .on_click(cx.listener(|view, _, _, cx| view.inspect_theirs(cx)));
            let mine = ui::button("keep-mine", "Keep yours", Weight::Plain, cx)
                .on_click(cx.listener(|view, _, _, cx| view.keeps_mine(cx)));
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().child(CHANGED_MEANWHILE))
                .child(theirs)
                .child(mine)
                .into_any_element()
        })
    }

    fn render_theirs(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(saved) = self.stands.saved() else {
            return ui::quiet("Their version is empty.", cx).into_any_element();
        };
        if saved.text.trim().is_empty() {
            self.theirs_selection = None;
            return ui::quiet("Their version is empty.", cx).into_any_element();
        }
        let key = format!("{}:{}", saved.hash, saved.text.len());
        let is_same = self
            .theirs_selection
            .as_ref()
            .is_some_and(|(cached, ..)| *cached == key);
        if !is_same {
            let handle = TextSelectionHandle::new(saved.text.clone(), cx);
            let refresh = handle.refresh_window_on_change(window, cx);
            self.theirs_selection = Some((key, handle, refresh));
        }
        let handle = self.theirs_selection.as_ref().unwrap().1.clone();
        let text = saved.text.clone();
        let look = look(cx);
        let body = div()
            .w_full()
            .p(px(12.))
            .rounded(ui::corner::CARD)
            .bg(look.raise)
            .text_size(ui::text::CONTROL)
            .line_height(relative(1.5))
            .text_color(look.text)
            .child(SelectableText::with_handle(
                "document-theirs-text",
                handle,
                text,
            ))
            .contain_text_selection("document-theirs-sel");
        ui::vertical_scroll("document-theirs", &self.theirs_scroll, body)
            .flex_1()
            .into_any_element()
    }

    fn render_markdown(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(parsed) = &self.parsed else {
            let empty = match self.is {
                Document::Brief => "No brief yet.",
                Document::Memory => "Nothing in MEMORY.md yet.",
            };
            return ui::quiet(empty, cx).into_any_element();
        };
        let view = cx.weak_entity();
        let follow = move |url: &str, _: &mut Window, cx: &mut App| {
            let url = url.to_owned();
            let _ = view.update(cx, |_, cx| cx.emit(CardEvent::OpenLink(url)));
        };
        let heading = |level: u8| match level {
            1 => px(18.),
            2 => px(16.),
            _ => ui::text::CONTROL,
        };
        let ground = Some(look(cx).raise_2);
        let text = ui::parsed_markdown(&parsed.view, heading, ground, cx, follow);
        let parsed_view = parsed.view.clone();
        let source = parsed.text.clone();
        let path = self.file_name();
        let thread = self.thread;
        let entity = cx.entity();
        let text = div()
            .child(text)
            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                let (selected, source_range) = {
                    let state = parsed_view.read(cx);
                    (state.selected_text(), state.selected_source_range())
                };
                let Some((reply_to, copy)) =
                    reply_menu::build_markdown_reply(path, &source, &selected, source_range)
                else {
                    return;
                };
                window.prevent_default();
                cx.stop_propagation();
                let reply_entity = entity.clone();
                let copy_entity = entity.clone();
                let lines = reply_menu::menu_lines(
                    reply_to,
                    copy,
                    move |reply_to, _, cx| {
                        reply_entity.update(cx, |_, cx| {
                            cx.emit(CardEvent::ReplyTo { thread, reply_to });
                        });
                    },
                    move |text, _, cx| {
                        copy_entity.update(cx, |_, cx| {
                            cx.emit(CardEvent::Copy(text));
                        });
                    },
                );
                entity.update(cx, |_, cx| {
                    cx.emit(CardEvent::ShowMenu {
                        title: "",
                        at: event.position,
                        lines,
                    });
                });
            });
        let scroll_id = match (self.is, self.shows_preview) {
            (Document::Brief, true) => "brief-preview",
            (Document::Brief, false) => "brief-markdown",
            (Document::Memory, _) => "memory-markdown",
        };
        ui::vertical_scroll(scroll_id, &self.scroll, text)
            .flex_1()
            .into_any_element()
    }

    fn render_field(&self) -> AnyElement {
        let label = match self.is {
            Document::Brief => "Brief",
            Document::Memory => "Memory",
        };
        let field = Textarea::new(&self.field)
            .appearance(false)
            .text_size(ui::text::CONTROL)
            .readonly(!self.stands.can_edit())
            .h(relative(1.))
            .aria_label(label);
        let field = ui_inspector::field(label, field).size_full();
        div()
            .flex_1()
            .min_h_0()
            .mx(px(-8.))
            .mt(px(-6.))
            .child(field)
            .into_any_element()
    }

    pub(super) fn render_body(
        &mut self,
        host: CardHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.follows(window, cx);
        let note = self.status_note().map(|says| {
            ui::quiet(says, cx)
                .flex_none()
                .line_height(relative(1.45))
                .into_any_element()
        });
        let content = match &self.stands {
            Stands::Loading { is_slow } => is_slow.then(|| ui::busy("Loading", cx)),
            Stands::Not { why } => Some(ui::quiet(why.clone(), cx).into_any_element()),
            _ if self.shows_markdown() => Some(self.render_markdown(cx)),
            _ if self.inspecting_theirs && self.is_behind() => Some(self.render_theirs(window, cx)),
            _ => Some(self.render_field()),
        };
        let trouble = self.trouble.as_deref().map(|why| ui::trouble_line(why, cx));
        let banners = [note, self.render_behind(cx), trouble]
            .into_iter()
            .flatten();
        CardFrame::new(host)
            .toolbar(self.render_top(cx))
            .banners(banners)
            .finish_padded(content)
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::{
        linux::mock_shell::{runs_in_a_window, until},
        shell::Shell,
    };
    use meh_client_mock::Scenario;
    use meh_link::icons::sum_of;
    use std::prelude::v1::test;

    #[test]
    fn a_cached_brief_uses_the_timestamp_as_given() {
        let when = Fresh::AsOf("As of 5 minutes ago".into());
        assert_eq!(query_note(when).as_deref(), Some("As of 5 minutes ago."));
    }

    const ITS_NAME: &str =
        "cards::space::document::tests::a_brief_is_only_saved_over_what_you_began_with";

    struct Its {
        view: Entity<DocumentView>,
        window: AnyWindowHandle,
    }

    impl Its {
        fn does<T>(
            &self,
            cx: &mut AsyncApp,
            does: impl FnOnce(&mut DocumentView, &mut Window, &mut Context<DocumentView>) -> T,
        ) -> T {
            let view = self.view.clone();
            let done = self.window.update(cx, |_, window, cx| {
                view.update(cx, |view, cx| {
                    view.follows(window, cx);
                    does(view, window, cx)
                })
            });
            done.unwrap()
        }

        async fn waits(
            &self,
            what: &str,
            cx: &mut AsyncApp,
            is: impl Fn(&DocumentView, &App) -> bool,
        ) {
            let (view, window) = (self.view.clone(), self.window);
            until(cx, what, |cx| {
                let seen = window.update(cx, |_, window, cx| {
                    view.update(cx, |view, cx| {
                        view.follows(window, cx);
                        is(view, cx)
                    })
                });
                seen.unwrap().then_some(())
            })
            .await;
        }

        fn types(&self, text: &str, cx: &mut AsyncApp) {
            self.does(cx, |view, window, cx| {
                let field = view.field.clone();
                field.update(cx, |field, cx| {
                    field.replace_all(text.to_owned(), window, cx)
                });
            });
        }

        fn text(view: &DocumentView, cx: &App) -> String {
            view.field.read(cx).value().to_string()
        }
    }

    #[test]
    fn a_brief_is_only_saved_over_what_you_began_with() {
        runs_in_a_window(ITS_NAME, Scenario::Spaces, saves);
    }

    async fn saves(shell: Entity<Shell>, window: AnyWindowHandle, cx: &mut AsyncApp) {
        let hub = cx.update(|cx| shell.read(cx).hub.clone());
        let (space, thread) = cx.update(|cx| {
            let spaces = &hub.read(cx).index.spaces;
            let home = spaces.iter().find(|(_, its)| its.name == "Home").unwrap();
            (*home.0, home.1.thread_id)
        });
        let opens = |cx: &mut AsyncApp| {
            let hub = hub.clone();
            let view = window.update(cx, |_, window, cx| {
                cx.new(|cx| {
                    let is = Document::Brief;
                    let mut view =
                        DocumentView::new(is, thread, space, OpenMode::Edit, hub, window, cx);
                    view.shown(cx);
                    view
                })
            });
            let view = view.unwrap();
            Its { view, window }
        };
        let its = opens(cx);
        its.waits("the brief", cx, |view, _| view.stands.can_edit())
            .await;
        let other = opens(cx);
        other
            .waits("the brief", cx, |view, _| view.stands.can_edit())
            .await;
        let began_with = its.does(cx, |view, _, cx| Its::text(view, cx));
        assert!(began_with.contains("Vaillant"));

        its.types("Mine", cx);
        its.does(cx, |view, _, _| assert!(view.can_save()));
        let again = opens(cx);
        again
            .waits("the draft", cx, |view, cx| Its::text(view, cx) == "Mine")
            .await;

        let puts = PutSpaceBrief {
            space,
            text: "Theirs".to_owned(),
            expected_hash: sum_of(began_with.as_bytes()),
        };
        cx.update(|cx| hub.update(cx, |hub, cx| drop(hub.does(puts, cx))));
        its.waits("what changed", cx, |view, _| view.is_behind())
            .await;
        its.does(cx, |view, _, cx| {
            assert!(!view.can_save(), "it would undo what they wrote");
            assert_eq!(Its::text(view, cx), "Mine");
            view.keeps_mine(cx);
        });
        its.does(cx, |view, window, cx| {
            assert!(view.can_save());
            view.saves(window, cx);
        });
        its.waits("it's saved", cx, |view, _| {
            view.edited.is_none() && !view.is_saving()
        })
        .await;
        its.does(cx, |view, _, cx| {
            assert_eq!(Its::text(view, cx), "Mine");
            let drafts = view.hub.read(cx).board.drafts();
            assert_eq!(drafts.text(&Document::Brief.draft(thread)), "");
        });

        its.types("Mine again", cx);
        its.does(cx, |view, window, cx| view.saves(window, cx));
        its.types("Mine, and more", cx);
        other.types("Typed next to it", cx);
        its.waits("it's saved", cx, |view, _| !view.is_saving())
            .await;
        its.does(cx, |view, _, cx| {
            assert_eq!(Its::text(view, cx), "Mine, and more");
            let drafts = view.hub.read(cx).board.drafts();
            let kept = drafts.text(&Document::Brief.draft(thread));
            assert_eq!(Edited::read(kept).unwrap().text, "Typed next to it");
        });

        let fresh = window
            .update(cx, |_, window, cx| {
                cx.new(|cx| {
                    let mut view = DocumentView::new(
                        Document::Brief,
                        thread,
                        space,
                        OpenMode::Edit,
                        hub.clone(),
                        window,
                        cx,
                    );
                    view.shown(cx);
                    view
                })
            })
            .unwrap();
        let fresh = Its {
            view: fresh,
            window,
        };
        fresh
            .waits("fresh brief", cx, |view, _| {
                view.stands.can_edit() && view.in_field_hash.is_some()
            })
            .await;
        let expected_hash = fresh.does(cx, |view, window, cx| {
            view.edited = None;
            view.follows(window, cx);
            let hash = view.stands.saved().unwrap().hash.clone();
            view.field.update(cx, |field, cx| {
                field.replace_and_mark_text_in_range(None, "ni", None, window, cx);
                assert!(field.is_composing());
            });
            hash
        });
        let puts = PutSpaceBrief {
            space,
            text: "Theirs".to_owned(),
            expected_hash: expected_hash.clone(),
        };
        cx.update(|cx| hub.update(cx, |hub, cx| drop(hub.does(puts, cx))));
        fresh
            .waits("remote save during ime", cx, |view, _| {
                view.stands
                    .saved()
                    .is_some_and(|saved| saved.hash != expected_hash)
            })
            .await;
        fresh.does(cx, |view, window, cx| {
            view.field.update(cx, |field, cx| {
                field.replace_text_in_range(None, "MINE ", window, cx);
                assert!(!field.is_composing());
            });
            view.typed(cx);
            assert!(
                view.is_behind(),
                "IME commit after a remote save must detect the conflict instead of overwriting Theirs"
            );
            assert!(!view.can_save());
        });
    }

    #[test]
    fn memory_opens_as_cached_markdown_and_edits_cleanly() {
        let name =
            "cards::space::document::tests::memory_opens_as_cached_markdown_and_edits_cleanly";
        runs_in_a_window(name, Scenario::Spaces, memory_markdown_and_edit);
    }

    async fn memory_markdown_and_edit(
        shell: Entity<Shell>,
        window: AnyWindowHandle,
        cx: &mut AsyncApp,
    ) {
        let hub = cx.update(|cx| shell.read(cx).hub.clone());
        let find_space = |name: &str, cx: &mut AsyncApp| {
            cx.update(|cx| {
                let spaces = &hub.read(cx).index.spaces;
                let found = spaces.iter().find(|(_, its)| its.name == name).unwrap();
                (*found.0, found.1.thread_id)
            })
        };
        let open_doc =
            |is: Document, space: SpaceId, thread: ThreadId, edit: bool, cx: &mut AsyncApp| {
                let hub = hub.clone();
                let view = window
                    .update(cx, |_, window, cx| {
                        cx.new(|cx| {
                            let mode = if edit { OpenMode::Edit } else { OpenMode::View };
                            let mut view =
                                DocumentView::new(is, thread, space, mode, hub, window, cx);
                            view.shown(cx);
                            view
                        })
                    })
                    .unwrap();
                Its { view, window }
            };

        let (home_space, home_thread) = find_space("Home", cx);
        let mem = open_doc(Document::Memory, home_space, home_thread, false, cx);
        mem.waits("home memory", cx, |view, _| view.stands.can_edit())
            .await;
        let first_id = mem.does(cx, |view, _, _| {
            assert!(!view.editing);
            assert!(view.shows_markdown());
            assert!(view.status_note().is_none());
            let parsed = view.parsed.as_ref().expect("parsed markdown cached");
            assert!(parsed.text.contains("Boiler serviced"));
            parsed.view.entity_id()
        });
        let second_id = mem.does(cx, |view, _, _| {
            view.parsed.as_ref().unwrap().view.entity_id()
        });
        assert_eq!(
            first_id, second_id,
            "unchanged markdown reuses TextViewState"
        );

        mem.does(cx, |view, window, cx| view.start_editing(window, cx));
        mem.types("Temporary draft", cx);
        mem.does(cx, |view, window, cx| {
            assert!(view.editing);
            assert!(view.can_save());
            view.cancel_editing(window, cx);
        });
        mem.does(cx, |view, _, cx| {
            assert!(!view.editing);
            assert!(view.edited.is_none());
            assert!(Its::text(view, cx).contains("Boiler serviced"));
            assert!(view.shows_markdown());
        });

        mem.does(cx, |view, window, cx| view.set_editing(true, window, cx));
        mem.types("# Updated\n\n- Fresh note", cx);
        mem.does(cx, |view, window, cx| view.saves(window, cx));
        mem.waits("memory saved", cx, |view, _| {
            !view.is_saving() && view.edited.is_none()
        })
        .await;
        mem.does(cx, |view, _, _| {
            assert!(!view.editing, "saving cleanly returns to rendered markdown");
            let parsed = view.parsed.as_ref().expect("markdown updated");
            assert_eq!(parsed.text, "# Updated\n\n- Fresh note");
            assert_eq!(parsed.view.entity_id(), first_id);
        });

        let (launch_space, launch_thread) = find_space("Launch", cx);
        let held = open_doc(Document::Memory, launch_space, launch_thread, false, cx);
        held.waits("launch memory", cx, |view, _| view.stands.can_edit())
            .await;
        held.does(cx, |view, window, cx| {
            assert!(!view.editing);
            assert!(
                view.status_note().is_none(),
                "read-only markdown view hides AGENT_IS_WORKING"
            );
            view.start_editing(window, cx);
            assert_eq!(view.status_note().as_deref(), Some(AGENT_IS_WORKING));
        });
        held.types("Blocked while agent works", cx);
        held.does(cx, |view, _, _| assert!(!view.can_save()));

        let (old_space, old_thread) = find_space("Old laptop", cx);
        let readonly = open_doc(Document::Memory, old_space, old_thread, false, cx);
        readonly
            .waits("old laptop memory", cx, |view, _| {
                view.stands.saved().is_some()
            })
            .await;
        readonly.does(cx, |view, _, _| {
            assert!(!view.stands.can_edit());
            assert!(view.shows_markdown());
            assert!(view.parsed.is_some());
            assert!(view.status_note().is_some());
        });
    }

    #[test]
    fn save_undo_race_safe_show_theirs_and_preview_attribution() {
        let name = "cards::space::document::tests::save_undo_race_safe_show_theirs_and_preview_attribution";
        runs_in_a_window(name, Scenario::Spaces, async |shell, window, cx| {
            let hub = cx.update(|cx| shell.read(cx).hub.clone());
            let (space, thread) = cx.update(|cx| {
                let spaces = &hub.read(cx).index.spaces;
                let home = spaces.iter().find(|(_, its)| its.name == "Home").unwrap();
                (*home.0, home.1.thread_id)
            });
            let view = window
                .update(cx, |_, window, cx| {
                    cx.new(|cx| {
                        let mut view = DocumentView::new(
                            Document::Brief,
                            thread,
                            space,
                            OpenMode::Edit,
                            hub.clone(),
                            window,
                            cx,
                        );
                        view.shown(cx);
                        view
                    })
                })
                .unwrap();
            let its = Its { view, window };
            its.waits("brief ready", cx, |view, _| view.stands.can_edit())
                .await;

            let original = its.does(cx, |view, _, cx| Its::text(view, cx));
            its.types("Draft B", cx);
            its.does(cx, |view, window, cx| {
                view.saves(window, cx);
                assert!(view.is_saving());
            });
            its.types(&original, cx);
            its.does(cx, |view, _, _| {
                assert_eq!(
                    view.edited.as_ref().map(|e| e.text.as_str()),
                    Some(original.as_str()),
                    "undoing back to pre-save text during an in-flight save must not clear self.edited"
                );
            });
            its.waits("save B completes", cx, |view, _| !view.is_saving())
                .await;
            its.does(cx, |view, _, cx| {
                assert!(
                    view.editing,
                    "undo during in-flight save must remain in editing mode"
                );
                assert_eq!(
                    Its::text(view, cx),
                    original,
                    "completing save B must not overwrite the user's undo back to A"
                );
                assert_eq!(
                    view.edited.as_ref().map(|e| e.text.as_str()),
                    Some(original.as_str())
                );
                assert_eq!(
                    view.edited.as_ref().map(|e| e.base_hash.as_str()),
                    view.stands.saved().map(|s| s.hash.as_str())
                );
            });

            let saved_hash = its.does(cx, |view, _, _| view.stands.saved().unwrap().hash.clone());
            its.types("My careful local draft", cx);
            let puts = PutSpaceBrief {
                space,
                text: "Remote update".to_owned(),
                expected_hash: saved_hash,
            };
            cx.update(|cx| hub.update(cx, |hub, cx| drop(hub.does(puts, cx))));
            its.waits("conflict arrives", cx, |view, _| view.is_behind())
                .await;
            its.does(cx, |view, _, cx| {
                view.inspect_theirs(cx);
                assert!(view.inspecting_theirs);
                assert_eq!(
                    view.edited.as_ref().map(|e| e.text.as_str()),
                    Some("My careful local draft"),
                    "clicking Show theirs must keep the local draft intact"
                );
                assert_eq!(Its::text(view, cx), "My careful local draft");
            });
            its.does(cx, |view, window, cx| {
                view.back_to_yours(window, cx);
                assert!(!view.inspecting_theirs);
                assert_eq!(
                    view.edited.as_ref().map(|e| e.text.as_str()),
                    Some("My careful local draft")
                );
            });
            its.does(cx, |view, window, cx| {
                view.inspect_theirs(cx);
                view.take_theirs(window, cx);
                assert!(!view.inspecting_theirs);
                assert!(view.edited.is_none());
                assert_eq!(Its::text(view, cx), "Remote update");
            });

            its.does(cx, |view, _, cx| {
                assert_eq!(view.file_name(), "BRIEF.md");
                assert!(view.has_content());
                view.set_preview(true, cx);
                assert_eq!(
                    view.file_name(),
                    "AGENTS.md",
                    "generated AGENTS.md preview must not be attributed to BRIEF.md"
                );
                view.set_preview(false, cx);
                if let Stands::Editable { saved, .. } = &mut view.stands {
                    saved.text = "   \n".to_owned();
                }
                assert!(
                    !view.has_content(),
                    "empty or whitespace-only saved documents must not qualify for ambient context"
                );
            });
        });
    }
}
