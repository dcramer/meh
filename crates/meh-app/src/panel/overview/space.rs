use super::{
    super::{MarkdownPreview, layout::CardHost},
    parts::{CARD_PADDING, CARD_SIDES, OverviewRow, OverviewSection, dot, section_header},
};
use crate::{
    icon_tiles,
    shell::{At, Shell},
    tab_drag::DragFrom,
    theme::look,
    ui::{self, Compact as _, Weight, rows, sentence},
};
use gpui_kit::{component::text::TextViewState, prelude::FluentBuilder as _, *};
use meh_client::{
    automations::{self, needs_attention},
    now_ms,
    query::{LiveQuery, Shows},
    spaces::{self, Document, Edited, Memory},
    tabs::{SpacePanel, Tab},
};
use meh_link::api::{
    SpaceSummary,
    automations::{AutomationSchedule, AutomationSummary},
    spaces::SpaceBrief,
};
use meh_proto::{id::SpaceId, thread::ThreadTarget};

const PREVIEW_MAX_HEIGHT: f32 = 5. * ui::COMPACT_LINE;
const PREVIEW_FADE_HEIGHT: f32 = 28.;

#[derive(Clone, Debug, PartialEq, Eq)]
enum DocumentState {
    Loading { is_slow: bool },
    Failed { why: String },
    Says(String),
    Here { hash: String, text: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DocumentPreview {
    state: DocumentState,
    note: Option<String>,
    can_edit: bool,
}

impl DocumentPreview {
    fn loading(is_slow: bool) -> Self {
        Self {
            state: DocumentState::Loading { is_slow },
            note: None,
            can_edit: false,
        }
    }

    fn failed(why: String) -> Self {
        Self {
            state: DocumentState::Failed { why },
            note: None,
            can_edit: false,
        }
    }

    fn here(hash: &str, text: &str, when_empty: &str) -> Self {
        let state = match text.trim().is_empty() {
            true => DocumentState::Says(when_empty.to_owned()),
            false => DocumentState::Here {
                hash: hash.to_owned(),
                text: text.to_owned(),
            },
        };
        Self {
            state,
            note: None,
            can_edit: true,
        }
    }

    fn of_brief(shows: Option<&Shows<SpaceBrief>>) -> Self {
        match shows {
            Some(Shows::Here { answer, is }) => Self {
                note: is.note(),
                ..Self::here(&answer.content_hash, &answer.text, "No brief yet.")
            },
            Some(Shows::Not { why }) => Self::failed(why.clone()),
            Some(Shows::NotYet { is_slow } | Shows::Before { is_slow, .. }) => {
                Self::loading(*is_slow)
            }
            None => Self::loading(false),
        }
    }

    fn of_memory(memory: Option<&Memory>) -> Self {
        let when_empty = "Nothing in MEMORY.md yet.";
        match memory {
            Some(Memory::Live { memory, .. }) => {
                Self::here(&memory.content_hash, &memory.text, when_empty)
            }
            Some(Memory::Snapshot { memory, says }) => Self {
                note: Some(says.clone()).filter(|says| !says.is_empty()),
                can_edit: false,
                ..Self::here(&memory.content_hash, &memory.text, when_empty)
            },
            Some(Memory::Unknown { why }) => Self {
                state: DocumentState::Says(why.clone()),
                note: None,
                can_edit: false,
            },
            Some(Memory::Not { why }) => Self::failed(why.clone()),
            Some(Memory::NotYet { is_slow }) => Self::loading(*is_slow),
            None => Self::loading(false),
        }
    }
}

fn automation_says(its: &AutomationSummary, now: u64) -> String {
    if !its.enabled {
        return match its.paused_reason {
            Some(reason) => {
                automations::describe_paused_reason(reason, its.paused_error.as_deref())
            }
            None => "Paused".to_owned(),
        };
    }
    let next = automations::format_next_run(its.next_run_ms, now, &its.timezone);
    let cadence = match (&its.schedule, &next) {
        (AutomationSchedule::Interval { every_ms }, Some(_)) => {
            automations::format_duration_short(*every_ms)
        }
        _ => automations::describe_cadence(&its.schedule, &its.timezone),
    };
    match next {
        Some(next) => format!("{cadence} · {next}"),
        None => cadence,
    }
}

impl Shell {
    pub(in crate::panel) fn space_shown(&self, cx: &App) -> Option<(SpaceId, SpaceSummary)> {
        let index = &self.hub.read(cx).index;
        let (space, its) = spaces::of_thread(index, self.side.thread?)?;
        Some((space, its.clone()))
    }

    pub(in crate::panel) fn main_space_shown(&self, cx: &App) -> Option<(SpaceId, SpaceSummary)> {
        let index = &self.hub.read(cx).index;
        let is_main = spaces::is_main_thread(index, self.side.thread?);
        self.space_shown(cx).filter(|_| is_main)
    }

    pub(super) fn render_space_documents(
        &mut self,
        host: CardHost,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (_, space) = self.main_space_shown(cx)?;
        let thread = self.side.thread?;
        let hub = self.hub.read(cx);
        let has_draft = [Document::Brief, Document::Memory].map(|document| {
            let text = hub.board.drafts().text(&document.draft(thread));
            Edited::read(text).is_some()
        });
        let brief = self.side.space_brief.all().next().map(LiveQuery::now);
        let memory = self.side.space_memory.all().next();
        let memory = memory.map(|live| Memory::now(&hub.index, live));
        let documents = [
            (SpacePanel::Brief, DocumentPreview::of_brief(brief.as_ref())),
            (
                SpacePanel::Memory,
                DocumentPreview::of_memory(memory.as_ref()),
            ),
        ];
        let ground = host.ground(&look(cx));
        let mut rows = vec![];
        for ((panel, preview), has_draft) in documents.into_iter().zip(has_draft) {
            let slot = match panel {
                SpacePanel::Memory => &mut self.side.space_memory_preview,
                _ => &mut self.side.space_brief_preview,
            };
            let markdown = match &preview.state {
                DocumentState::Here { hash, text } => sync_preview(slot, hash, text, cx),
                _ => {
                    *slot = None;
                    None
                }
            };
            let markdown =
                markdown.map(|its| render_preview(its, document_group(panel), ground, cx));
            rows.push(self.render_document(panel, preview, markdown, has_draft, window, cx));
        }
        rows.extend(self.render_space_projects(&space, cx));
        Some(rows::group(rows))
    }

    fn render_document(
        &self,
        panel: SpacePanel,
        preview: DocumentPreview,
        markdown: Option<AnyElement>,
        has_draft: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let name = panel.name();
        let group = document_group(panel);
        let edit = preview.can_edit.then(|| {
            document_action(
                format!("space-panel-edit-{name}"),
                format!("Edit {}", name.to_lowercase()),
                "Edit",
                cx,
            )
            .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                let in_tab = event.modifiers().secondary(cx);
                shell.open_space_document(panel, true, in_tab, window, cx);
            }))
            .into_any_element()
        });
        let has_failed = matches!(preview.state, DocumentState::Failed { .. });
        let retry = has_failed.then(|| {
            document_action(
                format!("space-panel-retry-{name}"),
                format!("Try to load {} again", name.to_lowercase()),
                "Try again",
                cx,
            )
            .on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                match panel {
                    SpacePanel::Memory => shell.side.space_memory.asks_again(),
                    _ => shell.side.space_brief.asks_again(),
                }
                cx.notify();
            }))
            .into_any_element()
        });
        let draft = has_draft.then(|| {
            ui::row_note("Draft".to_owned(), &look)
                .line_height(px(16.))
                .into_any_element()
        });
        let actions = [draft, edit, retry].into_iter().flatten().collect();
        let body = match preview.state {
            DocumentState::Here { .. } => markdown,
            DocumentState::Loading { is_slow } => {
                is_slow.then(|| preview_words("Loading…", cx).into_any_element())
            }
            DocumentState::Says(says) => Some(preview_words(says, cx).into_any_element()),
            DocumentState::Failed { why } => Some(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(dot(look.failed).mt(px(5.)))
                    .child(preview_words(sentence(&why), cx).flex_1().min_w_0())
                    .into_any_element(),
            ),
        };
        let note = preview
            .note
            .map(|says| preview_words(says, cx).text_color(look.quiet));
        let tab = Tab::space(panel);
        let drag = self.make_dragged_tab(tab, DragFrom::Overview, None, None, window, cx);
        let row = div()
            .id(SharedString::from(format!("space-panel-{name}")))
            .group(group)
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(CARD_PADDING);
        ui::pressable_row(row, name, &look)
            .child(section_header(name, None, actions, cx))
            .children(note)
            .children(body)
            .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                let in_tab = event.modifiers().secondary(cx);
                shell.open_space_document(panel, false, in_tab, window, cx);
            }))
            .when_some(drag, |row, drag| {
                row.on_drag(drag, self.tab_drag_constructor(cx))
            })
    }

    fn render_space_projects(
        &self,
        space: &SpaceSummary,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let projects = spaces::linked_projects(&self.hub.read(cx).index, space);
        if projects.is_empty() {
            return None;
        }
        let chips = projects.into_iter().map(|(id, name, icon)| {
            let tile = icon_tiles::project_tile_sized(&icon, px(14.), self.hub.read(cx), cx);
            ui::button_with_lead(
                SharedString::from(format!("space-project-{id}")),
                tile,
                format!("Project: {name}"),
                name,
                Weight::Plain,
                cx,
            )
            .compact()
            .role(Role::Link)
            .flex_shrink(1.)
            .min_w_0()
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.go(At::Project(id), window, cx);
            }))
        });
        let chips: Vec<_> = chips.collect();
        Some(
            div()
                .id("space-projects")
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(CARD_SIDES)
                .child(section_header("Projects", None, vec![], cx))
                .child(div().flex().flex_wrap().gap(px(6.)).children(chips)),
        )
    }

    pub(super) fn render_space_automations(
        &self,
        host: CardHost,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (space, _) = self.main_space_shown(cx)?;
        let owner = ThreadTarget::Space(space);
        let index = &self.hub.read(cx).index;
        let all: Vec<_> = automations::for_owner(index, owner)
            .into_iter()
            .cloned()
            .collect();
        let has_add_menu = host != CardHost::MainTab;
        let adds = !has_add_menu && automations::is_shown_for_owner(index, owner);
        if all.is_empty() && !adds {
            return None;
        }
        let add = adds.then(|| {
            let id = "new-space-automation".to_owned();
            document_action(id, "New automation".to_owned(), "New", cx)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.open_create_automation(Some(owner), window, cx);
                }))
                .into_any_element()
        });
        let now = now_ms();
        let count = all.len();
        let rows = all.into_iter().map(|its| {
            let id = SharedString::from(format!("space-automation-{}", its.id));
            let row = OverviewRow::new(id, its.name.clone()).line(automation_says(&its, now), cx);
            let row = match needs_attention(&its) {
                true => row.mark(dot(look(cx).failed)),
                false => row.icon("clock", cx),
            };
            let row = row.pressable(cx);
            self.opens_tab(row, Tab::automation(&its), window, cx)
                .into_any_element()
        });
        let rows = rows.collect();
        let section = OverviewSection::new("Automations");
        let section = match count {
            0 => section,
            count => section.count(count),
        };
        Some(section.action(add).rows(rows).render(cx))
    }
}

fn document_action(id: String, name: String, says: &'static str, cx: &App) -> Stateful<Div> {
    ui::button_named(SharedString::from(id), name, says, Weight::Quiet, cx)
        .compact_hangs_right()
        .my(px(-4.))
        .text_color(look(cx).quiet)
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn preview_words(says: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(ui::text::NOTE)
        .line_height(px(ui::COMPACT_LINE))
        .text_color(look(cx).faint)
        .overflow_hidden()
        .text_ellipsis()
        .line_clamp(2)
        .child(says.into())
}

fn document_group(panel: SpacePanel) -> SharedString {
    SharedString::from(format!("space-document-{}", panel.name()))
}

fn render_preview(
    (view, is_truncated): (Entity<TextViewState>, bool),
    group: SharedString,
    ground: Rgba,
    cx: &App,
) -> AnyElement {
    let look = look(cx);
    let overflows = move |view: &Entity<TextViewState>, cx: &App| {
        is_truncated || view.read(cx).bounds().size.height > px(PREVIEW_MAX_HEIGHT + 1.)
    };
    let did_overflow = overflows(&view, cx);
    let fade_to = |colour: Rgba| {
        linear_gradient(
            180.,
            linear_color_stop(colour.opacity(0.), 0.),
            linear_color_stop(colour, 1.),
        )
    };
    let (at_rest, when_hovered) = (fade_to(ground), fade_to(look.raise_2));
    let fade = did_overflow.then(|| {
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(PREVIEW_FADE_HEIGHT))
            .bg(at_rest)
            .group_hover(group, move |style| style.bg(when_hovered))
    });
    let content = ui::compact_markdown(&view, cx);
    let watches = canvas(
        move |_, _, cx| overflows(&view, cx) != did_overflow,
        |_, has_changed, window, _| {
            if has_changed {
                window.refresh();
            }
        },
    )
    .absolute()
    .size_0();
    div()
        .relative()
        .w_full()
        .max_h(px(PREVIEW_MAX_HEIGHT))
        .overflow_hidden()
        .child(content)
        .child(watches)
        .children(fade)
        .into_any_element()
}

fn sync_preview(
    slot: &mut Option<MarkdownPreview>,
    hash: &str,
    raw: &str,
    cx: &mut Context<Shell>,
) -> Option<(Entity<TextViewState>, bool)> {
    if raw.trim().is_empty() {
        *slot = None;
        return None;
    }
    let (snippet, truncated) = meh_client::markdown::preview_snippet(raw);
    if let Some(cached) = slot.as_mut() {
        if cached.hash == hash && cached.text == snippet {
            return Some((cached.view.clone(), cached.truncated));
        }
        cached.hash = hash.to_owned();
        cached.text = snippet.to_owned();
        cached.truncated = truncated;
        let text = snippet.to_owned();
        cached
            .view
            .update(cx, |state, cx| state.set_text(&text, cx));
        return Some((cached.view.clone(), cached.truncated));
    }
    let view = cx.new(|cx| TextViewState::markdown(snippet, cx));
    let watching = cx.observe(&view, |_, _, cx| cx.notify());
    *slot = Some(MarkdownPreview {
        hash: hash.to_owned(),
        text: snippet.to_owned(),
        truncated,
        view: view.clone(),
        _watching: watching,
    });
    Some((view, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_client::query::Fresh;
    use meh_link::api::spaces::SpaceMemory;
    use std::{prelude::v1::test, sync::Arc};

    fn brief(is: Fresh) -> DocumentPreview {
        let answer = SpaceBrief {
            text: "Buy oats".into(),
            content_hash: "a".into(),
            rendered_preview: String::new(),
        };
        let answer = Arc::new(answer);
        DocumentPreview::of_brief(Some(&Shows::Here { answer, is }))
    }

    #[test]
    fn an_old_brief_says_so_as_memory_does() {
        assert_eq!(brief(Fresh::Now).note, None);
        let old = brief(Fresh::AsOf("As of 5 minutes ago".into()));
        assert_eq!(old.note.as_deref(), Some("As of 5 minutes ago."));
        let failed = brief(Fresh::Failed("atlas is offline.".into()));
        assert_eq!(failed.note.as_deref(), Some("atlas is offline."));
        assert!(matches!(failed.state, DocumentState::Here { .. }));

        let memory = Memory::Snapshot {
            memory: Arc::new(SpaceMemory {
                text: "Likes oats".into(),
                ..SpaceMemory::default()
            }),
            says: "As of 5 minutes ago.".into(),
        };
        let memory = DocumentPreview::of_memory(Some(&memory));
        assert_eq!(memory.note, old.note);
        assert!(!memory.can_edit);
    }

    #[test]
    fn brief_and_memory_load_and_fail_alike() {
        for is_slow in [false, true] {
            let brief = DocumentPreview::of_brief(Some(&Shows::NotYet { is_slow }));
            let memory = DocumentPreview::of_memory(Some(&Memory::NotYet { is_slow }));
            assert_eq!(brief, memory);
            assert!(!brief.can_edit, "there's nothing to edit yet");
        }
        assert!(!DocumentPreview::of_brief(None).can_edit);
        assert_eq!(
            DocumentPreview::of_brief(None),
            DocumentPreview::of_memory(None)
        );
        let why = "The gateway didn't answer.".to_owned();
        let brief = DocumentPreview::of_brief(Some(&Shows::Not { why: why.clone() }));
        let memory = DocumentPreview::of_memory(Some(&Memory::Not { why: why.clone() }));
        assert_eq!(brief, memory);
        assert_eq!(brief.state, DocumentState::Failed { why });
        assert!(!brief.can_edit);
    }
}
