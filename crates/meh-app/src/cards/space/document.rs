use crate::{
    app_state::AppState,
    cards::CardEvent,
    panel::AROUND,
    rows::{segment, segments},
    theme::look,
    ui::{self, Weight},
    ui_inspector,
};
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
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
    is_saving: bool,
    shows_preview: bool,
    trouble: Option<String>,
    scroll: ScrollHandle,
}

impl EventEmitter<CardEvent> for DocumentView {}

impl DocumentView {
    pub(super) fn new(
        is: Document,
        thread: ThreadId,
        space: SpaceId,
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
            is_saving: false,
            shows_preview: false,
            trouble: None,
            scroll: ScrollHandle::new(),
        }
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
        let text = edited.map_or(&saved.text, |edited| &edited.text);
        if *text != self.in_field {
            self.in_field = text.clone();
            let text = text.clone();
            self.field
                .update(cx, |field, cx| field.set_value(text, window, cx));
        }
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        let text = self.field.read(cx).value().to_string();
        let Some(saved) = self.stands.saved().filter(|_| self.stands.can_edit()) else {
            return;
        };
        let base_hash = match &self.edited {
            Some(edited) => edited.base_hash.clone(),
            None => saved.hash.clone(),
        };
        let is_as_saved = text == saved.text;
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
        if let Some(edited) = self.edited.clone() {
            self.trouble = None;
            let edited = Edited {
                base_hash: hash,
                ..edited
            };
            self.replaces_draft(edited, cx);
        }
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
        is_open && self.edited.is_some() && !self.is_saving && !self.is_behind()
    }

    fn saves(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_save() {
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
        (self.is_saving, self.trouble) = (true, None);
        let sent = self.edited.clone();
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
        self.is_saving = false;
        match ended {
            Some(Ok(saved)) => {
                let since = self.edited.clone().filter(|now| Some(now) != sent.as_ref());
                let since = since.map(|now| Edited {
                    base_hash: saved.hash,
                    ..now
                });
                self.follows_draft(since, cx);
            }
            Some(Err(why)) => {
                if why.code == Some(ErrorCode::MovedOn) {
                    self.asks_again();
                } else {
                    self.trouble = Some(why.words());
                }
            }
            None => {}
        }
        cx.notify();
    }

    fn render_segments(&self, cx: &mut Context<Self>) -> Option<Div> {
        let choice =
            |id: &'static str, words: &'static str, is_preview: bool, cx: &mut Context<Self>| {
                segment(id, words, self.shows_preview == is_preview, cx).on_click(cx.listener(
                    move |view, _, _, cx| {
                        view.shows_preview = is_preview;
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

    fn render_top(&self, cx: &mut Context<Self>) -> AnyElement {
        let says = match &self.stands {
            Stands::ReadOnly { says, .. } => Some(says.clone()),
            Stands::Editable { says, .. } => says.clone(),
            _ => None,
        };
        let is_preview = self.shows_preview;
        let says = match (is_preview, &self.edited) {
            (true, Some(_)) => Some(SAVE_FIRST.to_owned()),
            _ => says,
        };
        let name = (self.is == Document::Memory && says.is_none())
            .then(|| ui::quiet(MEMORY_FILE, cx).flex_1().min_w_0());
        let says = says.map(|says| ui::quiet(says, cx).flex_1().min_w_0());
        let can_edit = self.stands.can_edit() && !is_preview;
        let save = (can_edit && self.edited.is_some()).then(|| {
            let can_save = self.can_save();
            ui::button("save-document", "Save", Weight::Main, cx)
                .children(ui_inspector::off(!can_save))
                .children(ui::working(self.is_saving, Weight::Main, cx))
                .when(!can_save, |button| button.opacity(0.5))
                .on_click(cx.listener(|view, _, window, cx| view.saves(window, cx)))
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .min_h(px(30.))
            .children(self.render_segments(cx))
            .children(says)
            .children(name)
            .children(save)
            .into_any_element()
    }

    fn render_behind(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        (self.is_behind() && !self.shows_preview && !self.is_saving).then(|| {
            let theirs = ui::button("take-theirs", "Show theirs", Weight::Plain, cx)
                .on_click(cx.listener(|view, _, _, cx| view.follows_draft(None, cx)));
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

    fn render_preview(&self, saved: &Saved, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.weak_entity();
        let follow = move |url: &str, _: &mut Window, cx: &mut App| {
            let url = url.to_owned();
            let _ = view.update(cx, |_, cx| cx.emit(CardEvent::OpenLink(url)));
        };
        let id = SharedString::from(format!("agents-md-{}", self.space));
        let heading = |level: u8| match level {
            1 => px(18.),
            2 => px(16.),
            _ => ui::CONTROL,
        };
        let ground = Some(look(cx).raise_2);
        let text = ui::markdown(id, saved.preview.clone(), heading, ground, cx, follow);
        ui::vertical_scroll("brief-preview", &self.scroll, text)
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
            .text_size(ui::CONTROL)
            .readonly(!self.stands.can_edit())
            .h(relative(1.))
            .aria_label(label);
        let field = ui_inspector::field(label, field).size_full();
        div()
            .flex_1()
            .min_h_0()
            .mx(px(-8.))
            .child(field)
            .into_any_element()
    }

    pub(super) fn render_body(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.follows(window, cx);
        let content = match &self.stands {
            Stands::Loading { is_slow } => is_slow.then(|| ui::busy("Loading", cx)),
            Stands::Not { why } => Some(ui::quiet(why.clone(), cx).into_any_element()),
            _ if self.shows_preview => self
                .stands
                .saved()
                .map(|saved| self.render_preview(saved, cx)),
            _ => Some(self.render_field()),
        };
        let trouble = self.trouble.as_deref();
        let trouble = trouble.map(|why| ui::trouble_line(why, cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(AROUND))
            .pb(px(AROUND))
            .text_size(ui::CONTROL)
            .child(self.render_top(cx))
            .children(self.render_behind(cx))
            .children(trouble)
            .children(content)
            .into_any_element()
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
                    let mut view = DocumentView::new(is, thread, space, hub, window, cx);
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
            view.edited.is_none() && !view.is_saving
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
        its.waits("it's saved", cx, |view, _| !view.is_saving).await;
        its.does(cx, |view, _, cx| {
            assert_eq!(Its::text(view, cx), "Mine, and more");
            let drafts = view.hub.read(cx).board.drafts();
            let kept = drafts.text(&Document::Brief.draft(thread));
            assert_eq!(Edited::read(kept).unwrap().text, "Typed next to it");
        });
    }
}
