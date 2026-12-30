mod context;
mod details;
mod tasks;

use self::tasks::Up;
pub(crate) use self::tasks::render_pull_request_row;
use super::{
    MarkdownPreview,
    layout::{AROUND, CardHost},
};
use crate::{
    cards::space::entry_icon_and_size,
    icon_tiles,
    overlays::{Kind, Line},
    shell::{At, Shell},
    tab_drag::DragFrom,
    theme::{AppTheme, MONO, button_ground, button_pointed_at, look},
    ui::{self, Ring as _, Weight},
    ui_inspector::Named as _,
};
use gpui_kit::{component::text::TextViewState, prelude::FluentBuilder as _, *};
use meh_client::{
    formatting, now_ms,
    overview::{self, Buttons, NOTHING_YET, Row, icon_or_puzzle},
    query::{LiveQuery, Shows},
    spaces::{self, Document, Edited, Memory},
    tabs::{Key, SpacePanel, Tab, is_same_key, read_url},
    views::{CHANGE, FILE},
};
use meh_link::api::{SpaceSummary, spaces::SpaceFiles};
use meh_proto::{
    id::SpaceId,
    pr::PULL_REQUEST_PANEL,
    shown_item::ShownItem,
    ui::{Glance, Tab as Plugin},
};
use serde_json::{Value, json};
use std::fmt::Display;

pub(crate) const BESIDE_A_ROW: f32 = 8.;
const ALL_PANELS: &str = "all-panels";
const PREVIEW_MAX_HEIGHT: f32 = 94.;
const PREVIEW_FADE_HEIGHT: f32 = 28.;
const PREVIEW_SNIPPET_BYTES: usize = 2048;
const PREVIEW_SNIPPET_LINES: usize = 24;

enum SpaceDocumentPreview {
    Markdown {
        view: Entity<TextViewState>,
        truncated: bool,
    },
    Message(String),
    Empty,
}

struct SpaceDocumentCard {
    panel: SpacePanel,
    preview: SpaceDocumentPreview,
    can_edit: bool,
    has_draft: bool,
}

struct OverviewBlocks<C, S> {
    tools: Option<C>,
    space_docs: Option<C>,
    work: Option<C>,
    artifacts: Option<S>,
    running: Option<S>,
    subthreads: Option<S>,
    space_automations: Option<S>,
    space_files: Option<S>,
    made: Option<S>,
    say: Option<C>,
    empty: Option<C>,
}

#[derive(Debug, PartialEq, Eq)]
enum OverviewItem<C, S> {
    Card(C),
    Section { item: S, divided: bool },
}

fn assemble_overview<C, S>(
    is_a_space: bool,
    is_heard: bool,
    blocks: OverviewBlocks<C, S>,
) -> Vec<OverviewItem<C, S>> {
    let mut items = Vec::new();
    let push_card = |items: &mut Vec<OverviewItem<C, S>>, card: Option<C>| {
        if let Some(card) = card {
            items.push(OverviewItem::Card(card));
        }
    };
    let push_section = |items: &mut Vec<OverviewItem<C, S>>, item: Option<S>| {
        if let Some(item) = item {
            let divided = !items.is_empty();
            items.push(OverviewItem::Section { item, divided });
        }
    };
    if is_a_space {
        push_card(&mut items, blocks.tools);
        push_card(&mut items, blocks.space_docs);
        if is_heard {
            push_card(&mut items, blocks.work);
            push_section(&mut items, blocks.artifacts);
            push_section(&mut items, blocks.running);
        }
        push_section(&mut items, blocks.subthreads);
        push_section(&mut items, blocks.space_automations);
        push_section(&mut items, blocks.space_files);
        if is_heard {
            push_section(&mut items, blocks.made);
            push_card(&mut items, blocks.say);
        }
    } else if is_heard {
        push_card(&mut items, blocks.tools);
        push_card(&mut items, blocks.work);
        push_section(&mut items, blocks.artifacts);
        push_section(&mut items, blocks.running);
        push_section(&mut items, blocks.subthreads);
        push_section(&mut items, blocks.made);
        push_card(&mut items, blocks.say);
        push_card(&mut items, blocks.empty);
    }
    items
}

pub(super) struct OpenRow {
    pub tab: Tab,
    pub more: String,
    pub when: String,
    pub is_new: bool,
    pub trailing: Option<AnyElement>,
}

impl Shell {
    pub fn render_overview(
        &mut self,
        host: CardHost,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let new_items = self.side_news(cx);
        let up = self.what_is_up(cx);
        let changes = self.that_opens(CHANGE, cx);
        let space = self.space_shown(cx);
        let is_a_space = space.is_some();
        let space_has_files_panel = space.as_ref().is_some_and(|(_, its)| !its.unavailable);
        let space_docs = self.render_space_documents(window, cx);
        let space_automations = self.render_space_automations(window, cx);
        let space_files = self.render_space_files(window, cx);
        let hidden_file_tool = space_has_files_panel
            .then(|| self.that_opens(FILE, cx))
            .flatten();
        let (say, tools) = self.without_a_place(changes.as_ref(), hidden_file_tool.as_ref());
        let tools = self.render_buttons(&tools, &new_items, window, cx);
        let say: Vec<_> = say
            .into_iter()
            .map(|it| {
                let is_new = has_new_key(&new_items, &Key::Tool(it.id.clone()));
                self.render_glance(it, is_new, window, cx)
            })
            .collect();
        let work = self.render_work(changes.as_deref(), window, cx);
        let running = self.render_running(&up, &new_items, window, cx);
        let subthreads = self.render_subthreads(cx);
        let artifacts = self.render_artifacts(window, cx);
        let made = self.render_made(&up, &new_items, window, cx);
        let is_empty = work.is_none()
            && running.is_none()
            && subthreads.is_none()
            && artifacts.is_none()
            && made.is_none()
            && say.is_empty();
        let trouble = self.side_trouble(cx);
        let is_empty =
            is_empty && !is_a_space && trouble.is_none() && self.newest_things().here().is_some();
        let is_heard = self.has_heard_of_panels(cx);
        let (tools, only_its_own) = match is_heard {
            true => (tools, None),
            false => (None, tools.filter(|_| is_a_space)),
        };
        let body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .px(px(AROUND))
            .pt(host.top_inset())
            .pb(px(18.))
            .map(|body| {
                let line = look(cx).line;
                let say = (!say.is_empty()).then(|| list(say).into_any_element());
                let empty = is_empty.then(|| {
                    ui::quiet(NOTHING_YET, cx)
                        .py(px(36.))
                        .flex()
                        .justify_center()
                        .into_any_element()
                });
                let items = assemble_overview(
                    is_a_space,
                    is_heard,
                    OverviewBlocks {
                        tools: tools.or(only_its_own).map(IntoElement::into_any_element),
                        space_docs,
                        work,
                        artifacts,
                        running,
                        subthreads,
                        space_automations,
                        space_files,
                        made,
                        say,
                        empty,
                    },
                )
                .into_iter()
                .map(|item| match item {
                    OverviewItem::Card(el) => el,
                    OverviewItem::Section { item, divided } => {
                        let sec = if divided {
                            item.pt(px(12.)).border_t_1().border_color(line)
                        } else {
                            item
                        };
                        sec.into_any_element()
                    }
                });
                body.children(items)
            })
            .children(trouble.map(|trouble| ui::quiet(trouble, cx)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(ui::vertical_scroll("overview-body", &self.side.overview_scroll, body).flex_1())
            .children(self.render_context(cx))
            .children(self.render_details(&up, window, cx))
            .into_any_element()
    }

    fn without_a_place(
        &self,
        changes: Option<&String>,
        hidden_file_tool: Option<&String>,
    ) -> (Vec<&Plugin>, Vec<&Plugin>) {
        let has_a_place = |plugin: &&Plugin| {
            plugin.below
                || plugin.id == PULL_REQUEST_PANEL
                || plugin.url.is_some()
                || Some(&plugin.id) == changes
                || Some(&plugin.id) == hidden_file_tool
        };
        let others = self.side.there.tabs.iter().filter(|it| !has_a_place(it));
        others.partition(|it| it.glance.is_some())
    }

    fn render_buttons(
        &self,
        tools: &[&Plugin],
        new_items: &[Tab],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let opened = self.hub.read(cx).index.panels_opened.clone();
        let Buttons { panels, all } = overview::buttons(tools, &opened.unwrap_or_default());
        let hidden_has_new = tools.iter().any(|tool| {
            !panels.iter().any(|shown| shown.id == tool.id)
                && has_new_key(new_items, &Key::Tool(tool.id.clone()))
        });
        let mut its = self.render_space_buttons(window, cx);
        its.extend(panels.into_iter().map(|it| {
            let is_new = has_new_key(new_items, &Key::Tool(it.id.clone()));
            self.render_tool_button(it, is_new, window, cx)
        }));
        its.extend(all.map(|says| {
            button(ALL_PANELS, "layout-grid", says, hidden_has_new, cx)
                .relative()
                .child(self.spots.record(ALL_PANELS.into()))
                .on_click(cx.listener(|shell, _, window, cx| {
                    let at = shell.spots.menu_from_the_left(ALL_PANELS);
                    shell.show_list(Kind::Panels(at), window, cx);
                }))
                .into_any_element()
        }));
        let has_some = !its.is_empty();
        has_some.then(|| div().flex().flex_wrap().gap(px(6.)).children(its))
    }

    pub(super) fn space_shown(&self, cx: &App) -> Option<(SpaceId, SpaceSummary)> {
        let index = &self.hub.read(cx).index;
        let (space, its) = spaces::of_thread(index, self.side.thread?)?;
        Some((space, its.clone()))
    }

    fn render_space_documents(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (_, _) = self.space_shown(cx)?;
        let thread = self.side.thread?;
        let (brief_draft, memory_draft, brief_now, memory_now) = {
            let hub = self.hub.read(cx);
            let has_draft = |doc: Document| {
                let text = hub.board.drafts().text(&doc.draft(thread));
                Edited::read(text).is_some()
            };
            let brief_now = self.side.space_brief.all().next().map(LiveQuery::now);
            let memory_now = self
                .side
                .space_memory
                .all()
                .next()
                .map(|live| Memory::now(&hub.index, live));
            (
                has_draft(Document::Brief),
                has_draft(Document::Memory),
                brief_now,
                memory_now,
            )
        };
        let (brief_preview, brief_can_edit) = match brief_now {
            Some(Shows::Here { answer, .. }) => match sync_preview(
                &mut self.side.space_brief_preview,
                &answer.content_hash,
                &answer.text,
                cx,
            ) {
                Some((view, truncated)) => {
                    (SpaceDocumentPreview::Markdown { view, truncated }, true)
                }
                None => (
                    SpaceDocumentPreview::Message("No brief yet.".to_owned()),
                    true,
                ),
            },
            Some(Shows::Not { why }) => {
                self.side.space_brief_preview = None;
                (SpaceDocumentPreview::Message(why), false)
            }
            Some(Shows::NotYet { is_slow: true } | Shows::Before { is_slow: true, .. }) => {
                self.side.space_brief_preview = None;
                (SpaceDocumentPreview::Message("Loading…".to_owned()), false)
            }
            _ => {
                self.side.space_brief_preview = None;
                (SpaceDocumentPreview::Empty, true)
            }
        };
        let (memory_preview, memory_can_edit) = match memory_now {
            Some(Memory::Live { memory, .. }) => match sync_preview(
                &mut self.side.space_memory_preview,
                &memory.content_hash,
                &memory.text,
                cx,
            ) {
                Some((view, truncated)) => {
                    (SpaceDocumentPreview::Markdown { view, truncated }, true)
                }
                None => (
                    SpaceDocumentPreview::Message("Nothing in MEMORY.md yet.".to_owned()),
                    true,
                ),
            },
            Some(Memory::Snapshot { memory, says }) => match sync_preview(
                &mut self.side.space_memory_preview,
                &memory.content_hash,
                &memory.text,
                cx,
            ) {
                Some((view, truncated)) => {
                    (SpaceDocumentPreview::Markdown { view, truncated }, false)
                }
                None => (SpaceDocumentPreview::Message(says), false),
            },
            Some(Memory::Unknown { why } | Memory::Not { why }) => {
                self.side.space_memory_preview = None;
                (SpaceDocumentPreview::Message(why), false)
            }
            Some(Memory::NotYet { is_slow: true }) => {
                self.side.space_memory_preview = None;
                (SpaceDocumentPreview::Message("Loading…".to_owned()), false)
            }
            _ => {
                self.side.space_memory_preview = None;
                (SpaceDocumentPreview::Empty, false)
            }
        };
        let brief = self.render_space_document_card(
            SpaceDocumentCard {
                panel: SpacePanel::Brief,
                preview: brief_preview,
                can_edit: brief_can_edit,
                has_draft: brief_draft,
            },
            window,
            cx,
        );
        let memory = self.render_space_document_card(
            SpaceDocumentCard {
                panel: SpacePanel::Memory,
                preview: memory_preview,
                can_edit: memory_can_edit,
                has_draft: memory_draft,
            },
            window,
            cx,
        );
        let look = look(cx);
        let projects = self.render_space_projects_footer(cx);
        Some(
            div()
                .flex()
                .flex_col()
                .rounded(px(8.))
                .bg(look.ink)
                .overflow_hidden()
                .child(brief)
                .child(div().h(px(1.)).bg(look.line))
                .child(memory)
                .when_some(projects, |card, footer| {
                    card.child(div().h(px(1.)).bg(look.line)).child(footer)
                })
                .into_any_element(),
        )
    }

    fn render_space_document_card(
        &self,
        card: SpaceDocumentCard,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let SpaceDocumentCard {
            panel,
            preview,
            can_edit,
            has_draft,
        } = card;
        let look = look(cx);
        let name = panel.name();
        let tab = Tab::space(panel);
        let group = SharedString::from(format!("space-doc-group-{name}"));
        let edit = can_edit.then(|| {
            ui::button_named(
                SharedString::from(format!("space-panel-edit-{name}")),
                format!("Edit {}", name.to_lowercase()),
                "Edit",
                Weight::Quiet,
                cx,
            )
            .h(px(22.))
            .px(px(7.))
            .text_size(px(12.))
            .text_color(look.quiet)
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                shell.open_space_document(panel, true, event.modifiers().secondary(cx), window, cx);
            }))
        });
        let head = div()
            .flex()
            .items_center()
            .gap(px(7.))
            .child(ui::icon(panel.icon()).size(px(14.)).text_color(look.quiet))
            .child(
                div()
                    .flex_none()
                    .text_size(ui::CONTROL)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(look.text)
                    .child(name),
            )
            .when(has_draft, |head| {
                head.child(note("Draft".to_owned(), &look))
            })
            .child(div().flex_1())
            .children(edit);
        let body = match preview {
            SpaceDocumentPreview::Markdown { view, truncated } => {
                let was_overflowing =
                    truncated || view.read(cx).bounds().size.height > px(PREVIEW_MAX_HEIGHT + 1.);
                let rest_fade = linear_gradient(
                    180.,
                    linear_color_stop(look.ink.opacity(0.), 0.),
                    linear_color_stop(look.ink, 1.),
                );
                let hover_fade = linear_gradient(
                    180.,
                    linear_color_stop(look.raise_2.opacity(0.), 0.),
                    linear_color_stop(look.raise_2, 1.),
                );
                let fade_group = group.clone();
                let watched = view.clone();
                let watch_overflow = canvas(
                    move |_, _, cx| {
                        let overflows = truncated
                            || watched.read(cx).bounds().size.height > px(PREVIEW_MAX_HEIGHT + 1.);
                        overflows != was_overflowing
                    },
                    |_, changed, window, _| {
                        if changed {
                            window.refresh();
                        }
                    },
                )
                .absolute()
                .size_0();
                Some(
                    div()
                        .relative()
                        .w_full()
                        .max_h(px(PREVIEW_MAX_HEIGHT))
                        .overflow_hidden()
                        .child(ui::compact_markdown(&view, cx))
                        .child(watch_overflow)
                        .when(was_overflowing, |box_div| {
                            box_div.child(
                                div()
                                    .absolute()
                                    .left_0()
                                    .right_0()
                                    .bottom_0()
                                    .h(px(PREVIEW_FADE_HEIGHT))
                                    .bg(rest_fade)
                                    .group_hover(fade_group, move |style| style.bg(hover_fade)),
                            )
                        })
                        .into_any_element(),
                )
            }
            SpaceDocumentPreview::Message(message) => Some(
                div()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(look.faint)
                    .overflow_hidden()
                    .text_ellipsis()
                    .line_clamp(2)
                    .child(message)
                    .into_any_element(),
            ),
            SpaceDocumentPreview::Empty => None,
        };
        let drag = self.make_dragged_tab(tab, DragFrom::Overview, None, None, window, cx);
        div()
            .id(SharedString::from(format!("space-panel-{name}")))
            .role(Role::Button)
            .named(name)
            .tab_index(0)
            .group(group)
            .flex()
            .flex_col()
            .gap(px(5.))
            .px(px(11.))
            .py(px(10.))
            .cursor_pointer()
            .hover(move |style| style.bg(look.raise_2))
            .ring(look.focus)
            .child(head)
            .children(body)
            .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                let in_tab = event.modifiers().secondary(cx);
                shell.open_space_document(panel, false, in_tab, window, cx);
            }))
            .when_some(drag, |card, drag| {
                card.on_drag(drag, self.tab_drag_constructor(cx))
            })
            .into_any_element()
    }

    fn render_space_automations(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let (space, _) = self.space_shown(cx)?;
        let owner = meh_proto::thread::ThreadTarget::Space(space);
        let (shown, items) = {
            let hub = self.hub.read(cx);
            let shown = meh_client::automations::is_shown_for_owner(&hub.index, owner);
            let items: Vec<(meh_link::api::automations::AutomationSummary, String)> = if shown {
                let now = now_ms();
                meh_client::automations::for_owner(&hub.index, owner)
                    .into_iter()
                    .map(|a| {
                        let sub = if a.enabled {
                            let next = meh_client::automations::format_next_run(
                                a.next_run_ms,
                                now,
                                &a.timezone,
                            );
                            match (&a.schedule, next) {
                                (
                                    meh_link::api::automations::AutomationSchedule::Interval {
                                        every_ms,
                                    },
                                    Some(next),
                                ) => {
                                    let cadence =
                                        meh_client::automations::format_duration_short(*every_ms);
                                    format!("{cadence} · {next}")
                                }
                                (_, Some(next)) => {
                                    let cadence = meh_client::automations::describe_cadence(
                                        &a.schedule,
                                        &a.timezone,
                                    );
                                    format!("{cadence} · {next}")
                                }
                                (_, None) => meh_client::automations::describe_cadence(
                                    &a.schedule,
                                    &a.timezone,
                                ),
                            }
                        } else if let Some(reason) = a.paused_reason {
                            meh_client::automations::describe_paused_reason(
                                reason,
                                a.paused_error.as_deref(),
                            )
                        } else {
                            "Paused".to_owned()
                        };
                        (a.clone(), sub)
                    })
                    .collect()
            } else {
                vec![]
            };
            (shown, items)
        };
        if !shown {
            return None;
        }
        let look = look(cx);
        let add = ui::button_named(
            "space-automations-new",
            "New space automation",
            "+ New",
            Weight::Quiet,
            cx,
        )
        .h(px(22.))
        .my(px(-3.))
        .px(px(6.))
        .mr(px(-6.))
        .text_size(px(12.))
        .text_color(look.quiet)
        .on_click(cx.listener(move |shell, _, window, cx| {
            shell.open_create_automation(Some(owner), window, cx);
        }))
        .into_any_element();
        let header = section_header(
            "Automations",
            (!items.is_empty()).then_some(items.len()),
            Some(add),
            cx,
        );

        let rows: Vec<AnyElement> = if items.is_empty() {
            vec![
                div()
                    .px(px(BESIDE_A_ROW))
                    .py(px(4.))
                    .text_size(px(12.))
                    .text_color(look.faint)
                    .child("No automations yet.")
                    .into_any_element(),
            ]
        } else {
            items
                .into_iter()
                .enumerate()
                .map(|(idx, (summary, sub))| {
                    let attention = meh_client::automations::needs_attention(&summary);
                    let dot_color = if attention {
                        look.failed
                    } else if summary.enabled {
                        look.added
                    } else {
                        look.faint
                    };
                    let tab = Tab::automation(&summary);
                    let drag = self.make_dragged_tab(
                        tab.clone(),
                        DragFrom::Overview,
                        None,
                        None,
                        window,
                        cx,
                    );
                    let name = summary.name.clone();
                    div()
                        .id(("space-automation", idx))
                        .role(Role::Button)
                        .named(name.clone())
                        .tab_index(0)
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(7.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(look.hover))
                        .ring(look.focus)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .child(div().size(px(7.)).rounded_full().bg(dot_color).flex_none())
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(look.text)
                                        .child(name),
                                ),
                        )
                        .child(
                            div()
                                .pl(px(14.))
                                .text_size(px(11.))
                                .text_color(if attention { look.failed } else { look.quiet })
                                .truncate()
                                .child(sub),
                        )
                        .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                            let in_tab = event.modifiers().secondary(cx);
                            shell.open_tab_where(tab.clone(), in_tab, window, cx);
                        }))
                        .when_some(drag, |row, drag| {
                            row.on_drag(drag, self.tab_drag_constructor(cx))
                        })
                        .into_any_element()
                })
                .collect()
        };

        Some(section(header, rows))
    }

    fn render_space_files(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let (_, its) = self.space_shown(cx)?;
        if its.unavailable {
            return None;
        }
        let now_query = self.side.space_files.all().next().map(LiveQuery::now);
        let entries = match &now_query {
            Some(Shows::Here { answer, .. }) => match &**answer {
                SpaceFiles::Folder { entries } => entries,
                SpaceFiles::File { .. } => return None,
            },
            _ => return None,
        };
        if entries.is_empty() {
            return None;
        }
        let look = look(cx);
        let now = now_ms();
        let ordered = spaces::files_in_order(entries);
        let total = ordered.len();
        let rows: Vec<AnyElement> = ordered
            .into_iter()
            .take(spaces::MOST_FILES_IN_OVERVIEW)
            .enumerate()
            .map(|(at, entry)| {
                let (icon, about) = entry_icon_and_size(entry);
                let when = formatting::ago(entry.changed_ms, now);
                let path = entry.name.clone();
                let drag = self.make_dragged_tab(
                    Tab::space(SpacePanel::Files),
                    DragFrom::Overview,
                    Some(json!({ "path": path })),
                    Some(entry.name.clone()),
                    window,
                    cx,
                );
                line(("space-file", at), entry.name.clone(), cx)
                    .items_center()
                    .h(px(32.))
                    .child(ui::icon(icon).text_color(look.quiet))
                    .child(name(entry.name.clone()))
                    .child(quietly(about, &look))
                    .child(note(when, &look))
                    .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                        shell.open_space_files(
                            Some(path.clone()),
                            event.modifiers().secondary(cx),
                            window,
                            cx,
                        );
                    }))
                    .when_some(drag, |row, drag| {
                        row.on_drag(drag, self.tab_drag_constructor(cx))
                    })
                    .into_any_element()
            })
            .collect();
        let all = (total > spaces::MOST_FILES_IN_OVERVIEW).then(|| {
            let says = format!("All {total}");
            let drag = self.make_dragged_tab(
                Tab::space(SpacePanel::Files),
                DragFrom::Overview,
                Some(json!({ "path": "" })),
                None,
                window,
                cx,
            );
            section_action("all-space-files", says, false, cx)
                .on_click(cx.listener(|shell, event: &ClickEvent, window, cx| {
                    shell.open_space_files(
                        Some(String::new()),
                        event.modifiers().secondary(cx),
                        window,
                        cx,
                    );
                }))
                .when_some(drag, |row, drag| {
                    row.on_drag(drag, self.tab_drag_constructor(cx))
                })
                .into_any_element()
        });
        Some(section(section_header("Files", Some(total), all, cx), rows))
    }

    fn render_space_projects_footer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, its) = self.space_shown(cx)?;
        let projects = {
            let hub = self.hub.read(cx);
            spaces::linked_projects(&hub.index, &its)
        };
        if projects.is_empty() {
            return None;
        }
        let look = look(cx);
        let chips: Vec<AnyElement> = projects
            .into_iter()
            .map(|(id, name, icon)| {
                let tile = icon_tiles::project_tile_sized(&icon, px(14.), self.hub.read(cx), cx);
                div()
                    .id(SharedString::from(format!("space-project-{id}")))
                    .role(Role::Link)
                    .named(format!("Project: {name}"))
                    .tab_index(0)
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(6.))
                    .h(px(24.))
                    .px(px(7.))
                    .rounded(px(6.))
                    .bg(button_ground(&look))
                    .text_size(px(12.5))
                    .cursor_pointer()
                    .hover(move |style| style.bg(button_pointed_at(&look)))
                    .ring(look.focus)
                    .child(tile)
                    .child(div().min_w_0().truncate().child(name))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.go(At::Project(id), window, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .px(px(11.))
                .py(px(8.))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(look.faint)
                        .mr(px(2.))
                        .child("Projects"),
                )
                .children(chips)
                .into_any_element(),
        )
    }

    fn render_space_buttons(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let panels = self.space_shown(cx).map(|(_, its)| spaces::panels(&its));
        let panels = panels
            .into_iter()
            .flatten()
            .filter(|panel| matches!(panel, SpacePanel::Files));
        let buttons = panels.map(|panel| {
            let tab = Tab::space(panel);
            let name = panel.name();
            let drag =
                self.make_dragged_tab(tab.clone(), DragFrom::Overview, None, None, window, cx);
            let id = SharedString::from(format!("space-panel-{name}"));
            button(id, panel.icon(), name.to_owned(), false, cx)
                .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                    let zoomed = event.modifiers().secondary(cx);
                    shell.open_tab_where(tab.clone(), zoomed, window, cx);
                }))
                .when_some(drag, |button, drag| {
                    button.on_drag(drag, self.tab_drag_constructor(cx))
                })
                .into_any_element()
        });
        buttons.collect()
    }

    pub fn panel_lines(&self, cx: &App) -> Vec<Line> {
        let changes = self.that_opens(CHANGE, cx);
        let hidden_file_tool = self
            .space_shown(cx)
            .is_some_and(|(_, its)| !its.unavailable)
            .then(|| self.that_opens(FILE, cx))
            .flatten();
        let (_, tools) = self.without_a_place(changes.as_ref(), hidden_file_tool.as_ref());
        let lines = tools.into_iter().map(|its| {
            let id = its.id.clone();
            Line {
                icon: Some(ui::known_icon(&its.icon)),
                ..Line::new(its.name.clone(), move |shell, window, cx| {
                    shell.open_tool(&id, Value::Null, window, cx);
                })
            }
        });
        lines.collect()
    }

    fn render_artifacts(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let thread = self.side.thread?;
        let show_archived = self.side.show_archived_artifacts;
        let (summaries, archived_count): (
            Vec<(meh_proto::artifact::ArtifactSummary, bool)>,
            usize,
        ) = {
            let hub = self.hub.read(cx);
            if hub.index.artifacts.is_empty() {
                return None;
            }
            let all =
                meh_client::artifact_store::thread_artifacts_filtered(&hub.index, thread, true);
            let archived_count = all
                .iter()
                .filter(|summary| summary.archived_at_ms.is_some())
                .count();
            let visible = all
                .into_iter()
                .filter(|summary| show_archived || summary.archived_at_ms.is_none())
                .map(|summary| {
                    let is_pinned =
                        hub.index.state.artifacts_pinned.get(&summary.id) == Some(&true);
                    (summary.clone(), is_pinned)
                })
                .collect();
            (visible, archived_count)
        };
        if summaries.is_empty() && archived_count == 0 {
            return None;
        }
        let total = summaries.len();
        let look = look(cx);
        let cards: Vec<AnyElement> = summaries
            .into_iter()
            .enumerate()
            .map(|(at, (summary, is_pinned))| {
                let artifact_id = summary.id;
                let is_archived = summary.archived_at_ms.is_some();
                let name = summary.name.clone();
                let icon_name = ui::known_icon(summary.icon.as_deref().unwrap_or("layout-grid"));
                let scope_tag = match summary.scope {
                    meh_proto::artifact::ArtifactScope::Space(_) => Some("Space"),
                    meh_proto::artifact::ArtifactScope::Project(_) => Some("Project"),
                    meh_proto::artifact::ArtifactScope::Global => Some("Global"),
                    meh_proto::artifact::ArtifactScope::Thread(_) => None,
                };
                let when = formatting::ago(summary.updated_at_ms, now_ms());
                let mut meta_parts: Vec<String> = Vec::new();
                if is_archived {
                    meta_parts.push("Archived".to_owned());
                }
                if let Some(scope) = scope_tag {
                    meta_parts.push(scope.to_owned());
                }
                meta_parts.push(format!("v{}", summary.latest_version));
                if !when.is_empty() {
                    meta_parts.push(when);
                }
                let subtitle = meta_parts.join(" · ");
                let tab = Tab::artifact(&summary);
                let open_tab = tab.clone();
                let menu_tab = tab.clone();
                let group = SharedString::from(format!("overview-artifact-{at}"));
                let pin_btn = (!is_archived).then(|| {
                    ui::icon_button(
                        ("overview-artifact-pin", at),
                        if is_pinned { "pin-off" } else { "pin" },
                        if is_pinned {
                            "Unpin from sidebar"
                        } else {
                            "Pin to sidebar"
                        },
                        &self.holes,
                        cx,
                    )
                    .size(px(24.))
                    .when(!is_pinned, |btn| {
                        btn.opacity(0.)
                            .group_hover(group.clone(), |s| s.opacity(1.))
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        cx.stop_propagation();
                        shell.pin_artifact(artifact_id, !is_pinned, window, cx);
                    }))
                });
                let drag = (!is_archived)
                    .then(|| {
                        self.make_dragged_tab(
                            open_tab.clone(),
                            DragFrom::Overview,
                            None,
                            None,
                            window,
                            cx,
                        )
                    })
                    .flatten();
                div()
                    .id(("artifact-card", at))
                    .group(group)
                    .role(Role::Button)
                    .named(name.clone())
                    .w_full()
                    .px(px(10.))
                    .py(px(9.))
                    .rounded(px(10.))
                    .bg(look.raise)
                    .border_1()
                    .border_color(look.line)
                    .when(is_archived, |el| el.opacity(0.65))
                    .cursor_pointer()
                    .hover(move |s| s.bg(look.raise_2))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .size(px(32.))
                            .flex_none()
                            .rounded(px(8.))
                            .bg(look.panel)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(ui::icon(icon_name).size(px(16.)).text_color(look.text)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(ui::CONTROL)
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(look.text)
                                            .child(name),
                                    )
                                    .when(summary.has_errors && !is_archived, |row| {
                                        row.child(ui::dot(look.failed).size(px(6.)).flex_none())
                                    }),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(if summary.has_errors && !is_archived {
                                        look.failed
                                    } else {
                                        look.quiet
                                    })
                                    .child(if summary.has_errors && !is_archived {
                                        format!("Error · {subtitle}")
                                    } else {
                                        subtitle
                                    }),
                            ),
                    )
                    .children(pin_btn)
                    .when_some(drag, |el, drag| {
                        el.on_drag(drag, self.tab_drag_constructor(cx))
                    })
                    .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                        let in_tab = event.modifiers().secondary(cx) || event.modifiers().control;
                        shell.open_tab_in(thread, open_tab.clone(), in_tab, window, cx);
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            let tab_split = menu_tab.clone();
                            let tab_full = menu_tab.clone();
                            let lines = vec![
                                crate::overlays::Line::new("Open in split", move |shell, w, cx| {
                                    shell.go_and_open_in_split(thread, tab_split.clone(), w, cx);
                                }),
                                crate::overlays::Line::new(
                                    "Open in full tab",
                                    move |shell, w, cx| {
                                        shell.open_tab_in(thread, tab_full.clone(), true, w, cx);
                                    },
                                ),
                                crate::overlays::Line::new(
                                    if is_pinned {
                                        "Unpin from sidebar"
                                    } else {
                                        "Pin to sidebar"
                                    },
                                    move |shell, window, cx| {
                                        shell.pin_artifact(artifact_id, !is_pinned, window, cx);
                                    },
                                ),
                            ];
                            shell.show_menu(event.position, lines, window, cx);
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        let overview_width = if self.is_narrow_workspace(window) {
            self.widths(window).beside_sidebar()
        } else {
            self.widths(window).right_pane()
        };
        let cols = (((overview_width - 32.0) / 210.0).floor() as usize)
            .clamp(1, 4)
            .min(total.max(1));
        let grid = if cols <= 1 {
            div().flex().flex_col().gap(px(6.)).children(cards)
        } else {
            let mut rows: Vec<AnyElement> = Vec::new();
            let mut iter = cards.into_iter();
            loop {
                let row_items: Vec<AnyElement> = iter.by_ref().take(cols).collect();
                if row_items.is_empty() {
                    break;
                }
                let missing = cols - row_items.len();
                let mut row = div().flex().gap(px(6.)).w_full();
                for card in row_items {
                    row = row.child(div().flex_1().min_w_0().child(card));
                }
                for _ in 0..missing {
                    row = row.child(div().flex_1().min_w_0());
                }
                rows.push(row.into_any_element());
            }
            div().flex().flex_col().gap(px(6.)).children(rows)
        };
        let toggle_archived = (archived_count > 0).then(|| {
            let label = if show_archived {
                "Hide archived".to_owned()
            } else {
                format!("Show archived ({archived_count})")
            };
            div()
                .id("overview-toggle-archived-artifacts")
                .named(label.clone())
                .flex()
                .flex_none()
                .items_center()
                .h(px(22.))
                .my(px(-3.))
                .px(px(6.))
                .mr(px(-6.))
                .rounded(px(5.))
                .cursor_pointer()
                .text_size(px(11.5))
                .line_height(px(16.))
                .text_color(look.quiet)
                .hover(move |s| s.bg(look.raise_2).text_color(look.text))
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.side.show_archived_artifacts = !shell.side.show_archived_artifacts;
                    cx.notify();
                }))
                .child(label)
                .into_any_element()
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(section_header(
                    "Artifacts",
                    (total > 0).then_some(total),
                    toggle_archived,
                    cx,
                ))
                .when(total > 0, |el| el.child(grid)),
        )
    }

    fn render_made(
        &self,
        up: &[Up],
        new_items: &[Tab],
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let is_up = |thing: &ShownItem| {
            up.iter().any(|up| {
                up.opens
                    .as_ref()
                    .is_some_and(|tab| is_same_key(&tab.key, &Tab::thing(thing).key))
            })
        };
        let all = &self.side.things;
        let icon_of = |by: &str| self.icon_of_screens(by, cx);
        let made = overview::made(all, &self.side.on_screen, is_up, icon_of);
        let shown_keys: Vec<_> = made
            .things
            .iter()
            .map(|row| row.tab.key.clone())
            .chain(
                up.iter()
                    .filter_map(|up| up.opens.as_ref().map(|t| t.key.clone())),
            )
            .collect();
        let all_has_news = new_items.iter().any(|item| {
            matches!(item.key, Key::Block { .. } | Key::Page(_))
                && !shown_keys.iter().any(|shown| is_same_key(shown, &item.key))
        });
        let live = made.live.into_iter().enumerate();
        let live = live.map(|(at, row)| {
            let is_new = has_new_key(new_items, &row.tab.key);
            self.render_shown(("on-screen", at), row, is_new, window, cx)
        });
        let mut rows: Vec<_> = live.collect();
        let things = made.things.into_iter().enumerate();
        rows.extend(things.map(|(at, row)| {
            let is_new = has_new_key(new_items, &row.tab.key);
            self.render_shown(("thing", at), row, is_new, window, cx)
        }));
        let all_action = made
            .all
            .map(|says| self.render_all(says, all_has_news, window, cx));
        if all.items.is_empty() && self.side_trouble(cx).is_none() {
            let why = self.newest_things().why_not();
            let why = why.map(|why| ui::quiet(why, cx).px(px(BESIDE_A_ROW)));
            rows.extend(why.map(IntoElement::into_any_element));
        }
        let total = (!all.items.is_empty()).then_some(all.items.len());
        (!rows.is_empty() || all_action.is_some()).then(|| {
            section(
                section_header(self.shown_by(cx), total, all_action, cx),
                rows,
            )
        })
    }

    pub(super) fn render_shown(
        &self,
        id: impl Into<ElementId>,
        row: Row,
        is_new: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let when = row.when(formatting::ago);
        let Row { tab, about, .. } = row;
        self.render_opens(
            id,
            OpenRow {
                tab,
                more: about,
                when,
                is_new,
                trailing: None,
            },
            window,
            cx,
        )
        .into_any_element()
    }

    fn render_all(
        &self,
        says: String,
        is_new: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tab = Tab::new(Key::Things, self.shown_by(cx), "list");
        let drag = self.make_dragged_tab(tab, DragFrom::Overview, None, None, window, cx);
        section_action("all-of-them", says, is_new, cx)
            .on_click(cx.listener(|shell, event: &ClickEvent, window, cx| {
                shell.open_all_things(event.modifiers().secondary(cx), window, cx);
            }))
            .when_some(drag, |row, drag| {
                row.on_drag(drag, self.tab_drag_constructor(cx))
            })
            .into_any_element()
    }

    pub(super) fn shown_by(&self, cx: &App) -> String {
        let profiles = &self.hub.read(cx).index.state.profiles;
        let profile = self.profile(cx).and_then(|id| profiles.get(&id));
        overview::shown_by(profile)
    }

    pub(super) fn plugin_tab(&self, plugin: &Plugin) -> Tab {
        if let Some(url) = plugin.url.as_deref().and_then(read_url) {
            self.side.tab_for(&url)
        } else {
            Tab::new(
                Key::Tool(plugin.id.clone()),
                &plugin.name,
                icon_or_puzzle(&plugin.icon),
            )
        }
    }

    pub(super) fn render_opens(
        &self,
        id: impl Into<ElementId>,
        open: OpenRow,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let OpenRow {
            tab,
            more,
            when,
            is_new,
            trailing,
        } = open;
        let look = look(cx);
        let id = id.into();
        let meta = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .when(is_new, |meta| meta.child(ui::dot(look.news).size(px(7.))))
            .child(note(when, &look));
        let drag = self.make_dragged_tab(tab.clone(), DragFrom::Overview, None, None, window, cx);
        line(id, tab.name.clone(), cx)
            .items_center()
            .h(px(32.))
            .child(ui::icon(&tab.icon).text_color(look.quiet))
            .child(name(tab.name.clone()))
            .child(quietly(more, &look))
            .child(meta)
            .children(trailing)
            .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                shell.open_tab_where(tab.clone(), event.modifiers().secondary(cx), window, cx);
            }))
            .when_some(drag, |row, drag| {
                row.on_drag(drag, self.tab_drag_constructor(cx))
            })
    }

    fn render_tool_button(
        &self,
        plugin: &Plugin,
        is_new: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = plugin.id.clone();
        let key = SharedString::from(format!("tool-{id}"));
        let drag = self.make_dragged_tab(
            self.plugin_tab(plugin),
            DragFrom::Overview,
            None,
            None,
            window,
            cx,
        );
        button(
            key,
            icon_or_puzzle(&plugin.icon),
            plugin.name.clone(),
            is_new,
            cx,
        )
        .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
            shell.open_tool_where(
                &id,
                Value::Null,
                event.modifiers().secondary(cx),
                window,
                cx,
            );
        }))
        .when_some(drag, |button, drag| {
            button.on_drag(drag, self.tab_drag_constructor(cx))
        })
        .into_any_element()
    }

    fn render_glance(
        &self,
        plugin: &Plugin,
        is_new: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let Glance {
            says,
            counts,
            more,
            failed,
        } = plugin.glance.clone().unwrap_or_default();
        let id = plugin.id.clone();
        let row_id = SharedString::from(format!("plugin-{id}"));
        let meta = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .when(failed, |meta| meta.child(ui::dot(look.failed)))
            .when(!failed && is_new, |meta| {
                meta.child(ui::dot(look.news).size(px(7.)))
            })
            .child(note(says, &look))
            .children(counts.map(|counts| added_and_removed(counts, &look)));
        let drag = self.make_dragged_tab(
            self.plugin_tab(plugin),
            DragFrom::Overview,
            None,
            None,
            window,
            cx,
        );
        line(row_id, plugin.name.clone(), cx)
            .items_center()
            .min_h(px(32.))
            .child(ui::icon(icon_or_puzzle(&plugin.icon)).text_color(look.quiet))
            .child(name(plugin.name.clone()))
            .child(quietly(more, &look))
            .child(meta)
            .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
                shell.open_tool_where(
                    &id,
                    Value::Null,
                    event.modifiers().secondary(cx),
                    window,
                    cx,
                );
            }))
            .when_some(drag, |row, drag| {
                row.on_drag(drag, self.tab_drag_constructor(cx))
            })
            .into_any_element()
    }
}

pub(crate) fn has_new_key(new_items: &[Tab], key: &Key) -> bool {
    new_items.iter().any(|item| is_same_key(&item.key, key))
}

fn button(
    id: impl Into<ElementId>,
    icon: &str,
    name: String,
    is_new: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    div()
        .id(id.into())
        .role(Role::Button)
        .named(name.clone())
        .tab_index(0)
        .flex()
        .flex_1()
        .min_w(px(110.))
        .items_center()
        .justify_center()
        .gap(px(7.))
        .h(px(32.))
        .px(px(9.))
        .rounded(px(6.))
        .bg(button_ground(&look))
        .text_size(ui::CONTROL)
        .cursor_pointer()
        .hover(move |style| style.bg(button_pointed_at(&look)))
        .ring(look.focus)
        .child(ui::icon(icon).size(px(14.)).text_color(look.quiet))
        .child(div().min_w_0().truncate().child(name))
        .when(is_new, |button| {
            button.child(ui::dot(look.news).size(px(7.)))
        })
}

pub(super) fn section_header(
    title: impl Into<SharedString>,
    count: Option<usize>,
    trailing: Option<AnyElement>,
    cx: &App,
) -> Div {
    let look = look(cx);
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(16.))
        .child(
            div()
                .text_size(px(11.5))
                .line_height(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(look.quiet)
                .child(title.into()),
        )
        .children(count.map(|count| {
            div()
                .text_size(px(11.5))
                .line_height(px(16.))
                .text_color(look.faint)
                .font_features(ui::even_digits())
                .child(count.to_string())
        }))
        .child(div().flex_1())
        .children(trailing)
}

pub(super) fn section_action(
    id: impl Into<ElementId>,
    says: String,
    is_new: bool,
    cx: &App,
) -> Stateful<Div> {
    let look = look(cx);
    div()
        .id(id.into())
        .role(Role::Button)
        .named(says.clone())
        .tab_index(0)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .h(px(22.))
        .my(px(-3.))
        .pl(px(6.))
        .pr(px(3.))
        .mr(px(-6.))
        .rounded(px(5.))
        .cursor_pointer()
        .text_size(px(12.))
        .line_height(px(16.))
        .text_color(look.faint)
        .hover(move |style| style.bg(look.raise_2).text_color(look.text))
        .ring(look.focus)
        .when(is_new, |action| {
            action.child(ui::dot(look.news).size(px(6.)))
        })
        .child(says)
        .child(
            ui::icon("chevron-right")
                .size(px(12.))
                .text_color(look.faint),
        )
}

pub(super) fn section(head: impl IntoElement, rows: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_col()
        .child(head)
        .when(!rows.is_empty(), |sec| sec.child(list(rows).mb(px(-4.))))
}

fn list(rows: Vec<AnyElement>) -> Div {
    div().flex().flex_col().mx(px(-BESIDE_A_ROW)).children(rows)
}

pub(crate) fn name(name: String) -> Div {
    div()
        .flex_none()
        .max_w(relative(0.6))
        .truncate()
        .font_weight(FontWeight::MEDIUM)
        .child(name)
}

pub(crate) fn quietly(words: String, look: &AppTheme) -> Div {
    let words = div().truncate().text_color(look.quiet).child(words);
    div().flex_1().min_w_0().child(words)
}

pub(crate) fn note(words: String, look: &AppTheme) -> Div {
    div()
        .flex_none()
        .text_size(px(12.))
        .text_color(look.faint)
        .child(words)
}

pub fn added_and_removed((added, removed): (impl Display, impl Display), look: &AppTheme) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(6.))
        .font_family(MONO)
        .text_size(px(12.))
        .child(div().text_color(look.added).child(format!("+{added}")))
        .child(div().text_color(look.removed).child(format!("−{removed}")))
}

fn row(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .gap(px(12.))
        .px(px(BESIDE_A_ROW))
        .rounded(px(6.))
        .text_size(ui::CONTROL)
        .line_height(px(20.))
}

pub(crate) fn clickable(row: Stateful<Div>, name: String, look: &AppTheme) -> Stateful<Div> {
    row.role(Role::Button)
        .named(name)
        .tab_index(0)
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .ring(look.focus)
}

pub(crate) fn arrow(is_open: bool, look: &AppTheme) -> Svg {
    let name = match is_open {
        true => "chevron-down",
        false => "chevron-right",
    };
    ui::icon(name).size(px(12.)).text_color(look.faint)
}

pub(crate) fn line(id: impl Into<ElementId>, name: String, cx: &App) -> Stateful<Div> {
    clickable(row(id), name, &look(cx))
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
    let (snippet, truncated) = preview_snippet(raw);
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

fn preview_snippet(raw: &str) -> (&str, bool) {
    let mut end = 0usize;
    for (lines, line) in raw.split_inclusive('\n').enumerate() {
        let next = end + line.len();
        if next > PREVIEW_SNIPPET_BYTES || lines >= PREVIEW_SNIPPET_LINES {
            if end == 0 {
                let mut cap = PREVIEW_SNIPPET_BYTES.min(raw.len());
                while cap > 0 && !raw.is_char_boundary(cap) {
                    cap -= 1;
                }
                return (&raw[..cap], cap < raw.len());
            }
            return (&raw[..end], true);
        }
        end = next;
    }
    (raw, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn preview_snippet_keeps_short_docs_and_bounds_large_ones() {
        let short = "# House\n\n- Boiler serviced.\n";
        assert_eq!(preview_snippet(short), (short, false));

        let many_lines = (0..40).map(|i| format!("- line {i}\n")).collect::<String>();
        let (snippet, truncated) = preview_snippet(&many_lines);
        assert!(truncated);
        assert_eq!(snippet.lines().count(), PREVIEW_SNIPPET_LINES);

        let one_huge_line = "é".repeat(PREVIEW_SNIPPET_BYTES);
        let (snippet, truncated) = preview_snippet(&one_huge_line);
        assert!(truncated);
        assert!(snippet.len() <= PREVIEW_SNIPPET_BYTES);
    }

    #[test]
    fn overview_places_work_above_artifacts_with_dividers() {
        let full = || OverviewBlocks {
            tools: Some("tools"),
            space_docs: Some("space_docs"),
            work: Some("work"),
            artifacts: Some("artifacts"),
            running: Some("running"),
            subthreads: Some("subthreads"),
            space_automations: Some("space_automations"),
            space_files: Some("space_files"),
            made: Some("made"),
            say: Some("say"),
            empty: None,
        };

        assert_eq!(
            assemble_overview(false, true, full()),
            vec![
                OverviewItem::Card("tools"),
                OverviewItem::Card("work"),
                OverviewItem::Section {
                    item: "artifacts",
                    divided: true,
                },
                OverviewItem::Section {
                    item: "running",
                    divided: true,
                },
                OverviewItem::Section {
                    item: "subthreads",
                    divided: true,
                },
                OverviewItem::Section {
                    item: "made",
                    divided: true,
                },
                OverviewItem::Card("say"),
            ]
        );

        assert_eq!(
            assemble_overview(true, true, full()),
            vec![
                OverviewItem::Card("tools"),
                OverviewItem::Card("space_docs"),
                OverviewItem::Card("work"),
                OverviewItem::Section {
                    item: "artifacts",
                    divided: true,
                },
                OverviewItem::Section {
                    item: "running",
                    divided: true,
                },
                OverviewItem::Section {
                    item: "subthreads",
                    divided: true,
                },
                OverviewItem::Section {
                    item: "space_automations",
                    divided: true,
                },
                OverviewItem::Section {
                    item: "space_files",
                    divided: true,
                },
                OverviewItem::Section {
                    item: "made",
                    divided: true,
                },
                OverviewItem::Card("say"),
            ]
        );

        assert_eq!(
            assemble_overview(
                false,
                true,
                OverviewBlocks::<&str, &str> {
                    tools: None,
                    space_docs: None,
                    work: None,
                    artifacts: Some("artifacts"),
                    running: Some("running"),
                    subthreads: None,
                    space_automations: None,
                    space_files: None,
                    made: None,
                    say: None,
                    empty: None,
                },
            ),
            vec![
                OverviewItem::Section {
                    item: "artifacts",
                    divided: false,
                },
                OverviewItem::Section {
                    item: "running",
                    divided: true,
                },
            ]
        );

        assert_eq!(
            assemble_overview(true, false, full()),
            vec![
                OverviewItem::Card("tools"),
                OverviewItem::Card("space_docs"),
                OverviewItem::Section {
                    item: "subthreads",
                    divided: true,
                },
                OverviewItem::Section {
                    item: "space_automations",
                    divided: true,
                },
                OverviewItem::Section {
                    item: "space_files",
                    divided: true,
                },
            ]
        );
    }
}
