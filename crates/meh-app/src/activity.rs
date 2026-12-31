use crate::{
    app_state::AppState,
    settings::page::centred,
    theme::{look, mix},
    ui::{
        self, Holes, Lit as _, Ring as _, busy, heading,
        segments::{segment, segments},
    },
    ui_inspector::{self, Named as _},
};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    prelude::FluentBuilder as _,
    *,
};
use meh_client::{
    activity::{
        Asked, By, Chart, Coverage, Fact, FilterChip, FilterKind, Granularity, Measure, Opens,
        Range, Row, TokenPart, TokenTone, agent_facts, beside, breakdown, chart, coverage,
        estimated_cost, headline, is_unknown, measure_tooltip, token_parts,
    },
    query::{LiveQuery, Shows},
};
use meh_link::api::activity::Activity;
use meh_proto::id::ThreadId;

const CHART: f32 = 140.;
const ROW: f32 = 30.;
const NARROW: usize = 28;
const MEASURE: Pixels = px(120.);

pub enum ActivityEvent {
    OpenThread(ThreadId),
}

pub struct ActivityView {
    hub: Entity<AppState>,
    holes: Holes,
    asked: Asked,
    query: Option<LiveQuery<Asked>>,
    active: bool,
    measure: Measure,
    by: By,
    hovered_bar: Option<usize>,
    expanded: bool,
    focus_search: bool,
    search: Option<Entity<InputState>>,
    coverage_open: bool,
    _watching: Subscription,
}

impl EventEmitter<ActivityEvent> for ActivityView {}

impl ActivityView {
    pub fn new(hub: Entity<AppState>, holes: Holes, cx: &mut Context<Self>) -> Self {
        let watching = cx.observe(&hub, |view, _, cx| {
            view.sync_query(cx);
            cx.notify();
        });
        Self {
            hub,
            holes,
            asked: Asked::default(),
            query: None,
            active: false,
            measure: Measure::default(),
            by: By::default(),
            hovered_bar: None,
            expanded: false,
            focus_search: false,
            search: None,
            coverage_open: false,
            _watching: watching,
        }
    }

    pub fn prepare(&mut self, asked: Asked, cx: &mut Context<Self>) {
        self.asked = Asked {
            range: self.asked.range,
            ..asked
        };
        self.hovered_bar = None;
        self.expanded = false;
        self.focus_search = false;
        self.search = None;
        if self.active {
            self.sync_query(cx);
        }
        cx.notify();
    }

    pub fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active && (!active || self.query.is_some()) {
            return;
        }
        self.active = active;
        if !active {
            self.hovered_bar = None;
            self.focus_search = false;
            self.search = None;
        }
        self.sync_query(cx);
        cx.notify();
    }

    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.asked = Asked::default();
        self.query = None;
        self.active = false;
        self.measure = Measure::default();
        self.by = By::default();
        self.hovered_bar = None;
        self.expanded = false;
        self.focus_search = false;
        self.search = None;
        self.coverage_open = false;
        cx.notify();
    }

    fn sync_query(&mut self, cx: &App) {
        if !self.active {
            self.query = None;
            return;
        }
        let board = &self.hub.read(cx).board;
        match &mut self.query {
            Some(shown) if shown.of() == &self.asked => {}
            Some(shown) => shown.turns_to(self.asked.clone()),
            none => *none = Some(board.shows(self.asked.clone())),
        }
    }

    fn shown(&self) -> Shows<Activity> {
        self.query
            .as_ref()
            .map_or(Shows::NotYet { is_slow: false }, LiveQuery::now)
    }

    fn asks_for(&mut self, change: impl FnOnce(&mut Self), cx: &mut Context<Self>) {
        change(self);
        self.sync_query(cx);
        cx.notify();
    }

    fn search_box(
        &mut self,
        words: SharedString,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, String) {
        let field = self.search.get_or_insert_with(|| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder(words.clone()));
            cx.subscribe(&field, |_, _, event, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
            field
        });
        if focus {
            field.update(cx, |field, cx| field.focus(window, cx));
        }
        let typed = field.read(cx).value().trim().to_owned();
        let input = ui::input(field).cleanable().aria_label(words.clone());
        (
            Some(ui_inspector::field(words, input).into_any_element()),
            typed,
        )
    }

    fn render_head(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let chips = self.asked.chips(&self.hub.read(cx).index);
        let shown = self.shown();
        let why_old = shown.here().and_then(|_| shown.why_not());
        let why_old = why_old.map(|why| ui::quiet(why, cx).whitespace_nowrap());
        let range = self.asked.range;
        let ranges = Range::ALL.map(|it| {
            segment(("range", it as usize), it.name(), it == range, cx).on_click(cx.listener(
                move |view, _, _, cx| {
                    view.asks_for(
                        |view| {
                            view.asked.set_range(it);
                            view.hovered_bar = None;
                        },
                        cx,
                    );
                },
            ))
        });
        let top = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .h(px(76.))
            .pt(px(20.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .gap(px(10.))
                    .child(heading("Activity"))
                    .children(why_old),
            )
            .child(segments(ranges, cx));
        let has_chips = !chips.is_empty();
        let chip_row = has_chips.then(|| self.render_filter_chips(chips, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(top)
            .children(chip_row)
    }

    fn render_filter_chips(
        &self,
        chips: Vec<FilterChip>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let many = chips.len() > 1;
        let look = look(cx);
        let items = chips.into_iter().enumerate().map(|(at, chip)| {
            let kind = chip.kind;
            let remove =
                ui::icon_button(("chip-clear", at), "x", chip.clear_label, &self.holes, cx)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.asks_for(
                            |view| {
                                view.search = None;
                                match kind {
                                    FilterKind::Time => view.asked.clear_time(),
                                    FilterKind::By(by) => {
                                        view.asked.forget(by);
                                        view.by = by;
                                    }
                                }
                                view.expanded = false;
                                view.focus_search = false;
                                view.hovered_bar = None;
                            },
                            cx,
                        );
                    }));
            div()
                .flex()
                .items_center()
                .min_w_0()
                .h(px(28.))
                .pl(px(10.))
                .rounded(ui::corner::CONTROL)
                .bg(look.raise)
                .text_size(ui::text::LABEL)
                .child(div().min_w_0().truncate().child(chip.label))
                .child(remove)
        });
        let clear_all = many.then(|| {
            div()
                .id("activity-clear-all")
                .role(Role::Button)
                .named("Clear all filters")
                .tab_index(0)
                .flex()
                .items_center()
                .h(px(28.))
                .px(px(10.))
                .rounded(ui::corner::CONTROL)
                .text_size(ui::text::LABEL)
                .text_color(look.quiet)
                .cursor_pointer()
                .hover(|style| style.bg(look.raise).text_color(look.text))
                .ring(look.focus)
                .child("Clear all")
                .on_click(cx.listener(|view, _, _, cx| {
                    view.asks_for(
                        |view| {
                            view.search = None;
                            view.asked.clear_filters();
                            view.by = By::Project;
                            view.hovered_bar = None;
                            view.expanded = false;
                            view.focus_search = false;
                        },
                        cx,
                    );
                }))
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .children(items)
            .children(clear_all)
    }

    fn render_what_was_done(
        &mut self,
        found: &Activity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let now = meh_client::now_ms();
        let built_chart = chart(found, &self.asked, self.measure, now);
        let facts = div()
            .flex()
            .gap(px(36.))
            .child(self.render_token_details(found, cx))
            .child(render_agent_facts(agent_facts(found), cx));
        let cov = coverage(found).map(|cov| self.render_coverage(cov, cx));
        div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .child(self.render_measures(found, cx))
            .child(self.render_chart(built_chart, cx))
            .child(self.render_breakdown(found, window, cx))
            .child(facts)
            .children(cov)
    }

    fn render_measures(
        &self,
        found: &Activity,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let look = look(cx);
        let chosen = self.measure;
        let each = Measure::ALL.map(|measure| {
            let on = measure == chosen;
            let tip = measure_tooltip(found, measure);
            div()
                .id(("measure", measure as usize))
                .role(Role::RadioButton)
                .aria_selected(on)
                .named(measure.name())
                .tab_index(0)
                .flex_1()
                .min_w(MEASURE)
                .p(px(10.))
                .rounded(ui::corner::CARD)
                .cursor_pointer()
                .lit(on.then_some(look.raise_2), look.raise)
                .ring(look.focus)
                .tooltip(ui::tip(tip, &self.holes))
                .child(
                    div()
                        .text_size(ui::text::LABEL)
                        .truncate()
                        .child(measure.name()),
                )
                .child(
                    div()
                        .text_size(px(23.))
                        .line_height(relative(1.35))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(headline(found, measure)),
                )
                .child(
                    ui::quiet(beside(found, measure), cx)
                        .text_size(ui::text::NOTE)
                        .truncate(),
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.asks_for(
                        |view| {
                            view.measure = measure;
                            view.hovered_bar = None;
                        },
                        cx,
                    );
                }))
        });
        div()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .mx(px(-10.))
            .children(each)
    }

    fn render_chart(&self, built: Chart, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look(cx);
        let hovered = self
            .hovered_bar
            .and_then(|at| built.bars.get(at))
            .map(|bar| bar.readout.clone());
        let readout = hovered.unwrap_or_else(|| built.description.clone());
        let gran_toggle = (self.asked.range == Range::Week).then(|| {
            let active = self.asked.granularity;
            let items = Granularity::ALL.map(|it| {
                segment(("granularity", it as usize), it.name(), it == active, cx).on_click(
                    cx.listener(move |view, _, _, cx| {
                        view.asks_for(
                            |view| {
                                view.asked.set_granularity(it);
                                view.hovered_bar = None;
                            },
                            cx,
                        );
                    }),
                )
            });
            segments(items, cx)
        });
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .min_h(px(30.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(12.))
                    .min_w_0()
                    .child(title(built.heading.clone()))
                    .child(ui::quiet(readout, cx).text_size(ui::text::NOTE).truncate()),
            )
            .children(gran_toggle);

        let show_labels = built.show_bar_labels;
        let dense = built.is_dense;
        let can_filter = built.can_filter_time;
        let between = if built.bars.len() > NARROW { 0.5 } else { 1. };
        let marks: Vec<_> = built
            .bars
            .iter()
            .map(|bar| (bar.mark.clone(), bar.is_selected))
            .collect();
        let columns = built.bars.into_iter().enumerate().map(|(at, bar)| {
            let height = if bar.share > 0. {
                (bar.share * CHART).max(crate::chart_marks::STEP)
            } else {
                0.
            };
            let label = (show_labels && bar.share > 0.).then(|| {
                div()
                    .px(px(3.))
                    .mb(px(4.))
                    .bg(look.ink)
                    .text_size(ui::text::NOTE)
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .child(bar.value.clone())
            });
            let bar_color = if bar.is_selected || self.hovered_bar == Some(at) {
                look.text
            } else {
                look.ring
            };
            let rect = div().h(px(height)).when(bar.share > 0., |el| {
                el.child(crate::chart_marks::vertical_bar(bar_color))
            });
            let rect = if show_labels {
                rect.w(relative(0.56)).max_w(px(50.))
            } else {
                rect.w_full().max_w(px(24.))
            };
            let clicked = bar.clone();
            let col = div()
                .id(("bar", at))
                .group("bar")
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .justify_end()
                .items_center()
                .px(px(between))
                .tooltip(ui::tip(bar.readout.clone(), &self.holes))
                .children(label)
                .child(rect)
                .on_hover(cx.listener(move |view, over: &bool, _, cx| {
                    let next = if *over {
                        Some(at)
                    } else if view.hovered_bar == Some(at) {
                        None
                    } else {
                        return;
                    };
                    if view.hovered_bar != next {
                        view.hovered_bar = next;
                        cx.notify();
                    }
                }));
            if !can_filter {
                return col;
            }
            col.role(Role::Button)
                .named(bar.readout)
                .when(!dense, |el| el.tab_index(0).ring(look.focus))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, _, cx| {
                    let bar = clicked.clone();
                    view.asks_for(
                        |view| {
                            view.asked.toggle_bar(&bar);
                            view.hovered_bar = None;
                        },
                        cx,
                    );
                }))
        });

        let has_all = marks.iter().all(|(mark, _)| mark.is_some());
        let mark_els = marks.into_iter().map(|(mark, selected)| {
            let mark = mark.map(|mark| {
                let text = if selected {
                    div().text_color(look.text).child(mark)
                } else {
                    ui::quiet(mark, cx)
                };
                div()
                    .absolute()
                    .left_0()
                    .when(has_all && !dense, |mark| mark.right_0().text_center())
                    .whitespace_nowrap()
                    .text_size(ui::text::NOTE)
                    .child(text)
            });
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(16.))
                .children(mark)
        });

        let has_axis = !built.axis_top.is_empty();
        let y_axis = has_axis.then(|| {
            div()
                .w(px(40.))
                .flex_none()
                .h(px(CHART + 12.))
                .my(px(-6.))
                .flex()
                .flex_col()
                .justify_between()
                .items_end()
                .text_size(ui::text::FINE)
                .line_height(px(12.))
                .child(ui::quiet(built.axis_top, cx))
                .child(ui::quiet(built.axis_mid, cx))
                .child(ui::quiet("0", cx))
        });

        let grid_top = has_axis.then(|| {
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .border_t_1()
                .border_color(look.line)
        });
        let grid_mid = has_axis.then(|| {
            div()
                .absolute()
                .top(px(CHART / 2.))
                .left_0()
                .right_0()
                .border_t_1()
                .border_color(look.line)
        });

        let plot = div()
            .relative()
            .h(px(CHART))
            .border_b_1()
            .border_color(look.line)
            .children(grid_top)
            .children(grid_mid)
            .child(div().absolute().inset_0().flex().children(columns));

        div()
            .id("bars")
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(header)
            .child(
                div().flex().gap(px(8.)).children(y_axis).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(plot)
                        .child(div().flex().children(mark_els)),
                ),
            )
    }

    fn render_breakdown(
        &mut self,
        found: &Activity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let focus_search = std::mem::take(&mut self.focus_search);
        let (chosen, measure, expanded) = (self.by, self.measure, self.expanded);
        let pre = {
            let hub = self.hub.read(cx);
            breakdown(
                found,
                &self.asked,
                &hub.index,
                chosen,
                measure,
                expanded,
                "",
            )
        };
        let search_placeholder = format!("Search {}", chosen.plural());
        let (search_field, typed) = if expanded && pre.can_search {
            self.search_box(search_placeholder.into(), focus_search, window, cx)
        } else {
            (None, String::new())
        };
        let searching = !typed.is_empty();
        let shown = if searching {
            let hub = self.hub.read(cx);
            breakdown(
                found,
                &self.asked,
                &hub.index,
                chosen,
                measure,
                expanded,
                &typed,
            )
        } else {
            pre
        };
        let by = By::ALL.map(|by| {
            segment(("by", by as usize), by.name(), by == chosen, cx).on_click(cx.listener(
                move |view, _, _, cx| {
                    view.asks_for(
                        |view| {
                            view.search = None;
                            view.by = by;
                            view.expanded = false;
                            view.focus_search = false;
                        },
                        cx,
                    );
                },
            ))
        });

        let is_empty = shown.rows.is_empty();
        let has_percent = shown.rows.iter().any(|row| row.percent.is_some());
        let nothing = if searching {
            "No matches"
        } else if is_unknown(found, measure) {
            "Not counted yet"
        } else {
            "Nothing yet"
        };
        let name_width = if chosen == By::Thread {
            px(260.)
        } else {
            px(180.)
        };
        let rows: Vec<_> = shown
            .rows
            .into_iter()
            .enumerate()
            .map(|(at, row)| self.render_part(at, row, has_percent, name_width, cx))
            .collect();

        let look = look(cx);
        let toggle = shown.toggle_label.map(|label| {
            let should_focus = shown.can_search;
            div()
                .id("activity-search-toggle")
                .role(Role::Button)
                .named(label.clone())
                .tab_index(0)
                .text_size(ui::text::NOTE)
                .text_color(look.quiet)
                .cursor_pointer()
                .hover(|style| style.text_color(look.text))
                .ring(look.focus)
                .child(label)
                .on_click(cx.listener(move |view, _, _, cx| {
                    let next = !view.expanded;
                    if !next {
                        view.search = None;
                    }
                    view.expanded = next;
                    view.focus_search = next && should_focus;
                    cx.notify();
                }))
        });

        let summary = shown
            .summary
            .map(|words| ui::quiet(words, cx).text_size(ui::text::LABEL));

        let footer = (!is_empty || searching || expanded).then(|| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .pt(px(4.))
                .child(ui::quiet(shown.hint, cx).text_size(ui::text::NOTE))
                .children(toggle)
        });

        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(title(shown.heading))
                    .child(segments(by, cx)),
            )
            .children(summary)
            .children(search_field)
            .child(div().mx(px(-8.)).children(rows).when(is_empty, |all| {
                all.child(ui::quiet(nothing, cx).px(px(8.)).py(px(7.)))
            }))
            .children(footer)
    }

    fn render_part(
        &self,
        at: usize,
        row: Row,
        has_percent: bool,
        name_width: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        let value = if row.is_other {
            ui::quiet(row.says, cx)
        } else {
            div().child(row.says)
        };
        let percent = has_percent.then(|| {
            ui::quiet(row.percent.unwrap_or_else(|| "–".into()), cx)
                .w(px(50.))
                .flex_none()
                .text_right()
                .text_size(ui::text::NOTE)
        });
        let tip = row.name.clone();
        let line = div()
            .id(("part", at))
            .group("part")
            .flex()
            .items_center()
            .gap(px(12.))
            .h(px(ROW))
            .px(px(8.))
            .rounded(ui::corner::CONTROL)
            .text_size(ui::text::LABEL)
            .tooltip(ui::tip(tip, &self.holes))
            .child(
                div()
                    .w(name_width)
                    .flex_none()
                    .truncate()
                    .when(row.is_other, |el| el.text_color(look.quiet))
                    .child(row.name.clone()),
            )
            .child(
                div().flex_1().min_w(px(60.)).child(
                    div()
                        .relative()
                        .h(px(8.))
                        .w(relative(row.share.max(0.01)))
                        .min_w(px(crate::chart_marks::STEP))
                        .child(crate::chart_marks::horizontal_bar(look.ring))
                        .child(
                            crate::chart_marks::horizontal_bar(look.text)
                                .absolute()
                                .inset_0()
                                .invisible()
                                .group_hover("part", |el| el.visible()),
                        ),
                ),
            )
            .child(value.w(px(72.)).flex_none().text_right())
            .children(percent);
        let line = match row.opens {
            Opens::Nothing => {
                return line.into_any_element();
            }
            Opens::Thread(thread) => line.on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(ActivityEvent::OpenThread(thread));
            })),
            Opens::Only(asked, pivot) => line.on_click(cx.listener(move |view, _, _, cx| {
                let asked = (*asked).clone();
                view.asks_for(
                    |view| {
                        view.search = None;
                        view.asked = asked;
                        view.by = pivot;
                        view.expanded = false;
                        view.focus_search = false;
                        view.hovered_bar = None;
                    },
                    cx,
                );
            })),
            Opens::Expand => line.on_click(cx.listener(|view, _, _, cx| {
                view.expanded = true;
                view.focus_search = true;
                cx.notify();
            })),
        };
        line.role(Role::Link)
            .named(row.name)
            .tab_index(0)
            .cursor_pointer()
            .hover(|style| style.bg(look.raise))
            .ring(look.focus)
            .into_any_element()
    }

    fn render_token_details(&self, found: &Activity, cx: &App) -> impl IntoElement + use<> {
        let look = look(cx);
        let parts = token_parts(found);
        let total: u64 = parts.iter().map(|it| it.amount).sum();
        let strip = (total > 0).then(|| {
            let mut timeline_slices = Vec::new();
            let segments: Vec<_> = parts
                .iter()
                .filter(|it| it.amount > 0)
                .map(|part| {
                    let tone = token_tone_color(part.tone, &look);
                    let share = part.amount as f32 / total as f32;
                    timeline_slices.push(crate::chart_marks::TimelineSlice {
                        share,
                        colour: tone,
                        priority: 1,
                    });
                    let tip = format!("{} · {}", part.name, part.percent);
                    div()
                        .id(("token-seg", part.tone as usize))
                        .h_full()
                        .w(relative(share))
                        .min_w(px(3.))
                        .tooltip(ui::tip(tip, &self.holes))
                })
                .collect();
            div()
                .relative()
                .h(px(8.))
                .w_full()
                .mt(px(8.))
                .mb(px(8.))
                .child(
                    crate::chart_marks::timeline(timeline_slices, look.quiet)
                        .absolute()
                        .inset_0(),
                )
                .child(div().absolute().inset_0().flex().children(segments))
        });
        let rows = parts.into_iter().map(|part: TokenPart| {
            let swatch = div()
                .size(px(7.))
                .rounded(px(2.))
                .flex_none()
                .bg(token_tone_color(part.tone, &look));
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .h(px(28.))
                .text_size(ui::text::LABEL)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(swatch)
                        .child(part.name),
                )
                .child(ui::quiet(part.says, cx))
        });
        let cost = estimated_cost(found).map(|amount| {
            div()
                .mt(px(12.))
                .px(px(12.))
                .py(px(10.))
                .rounded(ui::corner::CARD)
                .bg(look.raise)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(div().text_size(ui::text::LABEL).child("Estimated API cost"))
                        .child(
                            div()
                                .text_size(ui::text::DIALOG_TITLE)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(amount),
                        ),
                )
                .child(
                    ui::quiet("Known rates only. Your bill may differ.", cx)
                        .text_size(ui::text::NOTE)
                        .mt(px(4.)),
                )
        });
        div()
            .flex_1()
            .min_w_0()
            .child(title("Tokens"))
            .children(strip)
            .children(rows)
            .children(cost)
    }

    fn render_coverage(&self, cov: Coverage, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = look(cx);
        let open = self.coverage_open;
        let toggle = div()
            .id("activity-coverage")
            .role(Role::Button)
            .aria_expanded(open)
            .named("Data coverage")
            .tab_index(0)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .cursor_pointer()
            .ring(look.focus)
            .child(title("Data coverage"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(ui::quiet(cov.summary, cx).text_size(ui::text::NOTE))
                    .child(
                        ui::icon(if open { "minus" } else { "plus" })
                            .size(px(14.))
                            .text_color(look.quiet),
                    ),
            )
            .on_click(cx.listener(|view, _, _, cx| {
                view.coverage_open = !view.coverage_open;
                cx.notify();
            }));
        let details = open.then(|| {
            let rows = cov.rows.into_iter().map(|(name, says)| {
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(26.))
                    .text_size(ui::text::LABEL)
                    .child(name)
                    .child(ui::quiet(says, cx))
            });
            div()
                .flex()
                .flex_col()
                .pt(px(8.))
                .children(rows)
                .child(ui::quiet(cov.note, cx).text_size(ui::text::NOTE).pt(px(6.)))
        });
        div()
            .rounded(ui::corner::CARD)
            .bg(look.raise)
            .px(px(12.))
            .py(px(10.))
            .child(toggle)
            .children(details)
    }
}

impl Render for ActivityView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let shown = self.shown();
        let content = match &shown {
            Shows::Here { answer, .. } | Shows::Before { answer, .. } => {
                let is_old = matches!(shown, Shows::Before { is_slow: true, .. });
                let found = self.render_what_was_done(answer, window, cx);
                found.when(is_old, |found| found.opacity(ui::OLD))
            }
            Shows::Not { why } => div().child(ui::quiet(why.clone(), cx)),
            Shows::NotYet { is_slow } => {
                div().when(*is_slow, |page| page.child(busy("Asking your gateway", cx)))
            }
        };
        let page = div()
            .flex()
            .flex_col()
            .gap(px(20.))
            .pb(px(40.))
            .child(self.render_head(cx))
            .child(content);
        div()
            .id("activity-page")
            .size_full()
            .overflow_y_scroll()
            .text_color(look(cx).text)
            .text_size(ui::text::CONTROL)
            .font_features(ui::even_digits())
            .child(centred(page))
    }
}

fn token_tone_color(tone: TokenTone, look: &crate::theme::AppTheme) -> Rgba {
    match tone {
        TokenTone::CacheRead => mix(look.ring, look.text, 0.58),
        TokenTone::CacheWrite => mix(look.ring, look.text, 0.30),
        TokenTone::Output => look.text,
        TokenTone::NewInput => look.ring,
    }
}

fn title(words: impl Into<SharedString>) -> Div {
    div()
        .text_size(ui::text::CONTROL)
        .font_weight(FontWeight::SEMIBOLD)
        .child(words.into())
}

fn render_agent_facts(facts: Vec<Fact>, cx: &App) -> impl IntoElement + use<> {
    let rows = facts.into_iter().map(|(name, says)| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .h(px(28.))
            .text_size(ui::text::LABEL)
            .child(name)
            .child(ui::quiet(says, cx))
    });
    div()
        .flex_1()
        .min_w_0()
        .child(title("Agents").mb(px(6.)))
        .children(rows)
}

#[cfg(test)]
mod tone_tests {
    use super::*;
    use crate::theme::AppTheme;
    use meh_client::theme::{Theme, ThemePalette};
    use std::prelude::v1::test;

    fn luminance(c: Rgba) -> f32 {
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
    }

    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    #[test]
    fn token_tones_clear_mark_contrast_on_every_theme() {
        let tones = [
            TokenTone::NewInput,
            TokenTone::CacheWrite,
            TokenTone::CacheRead,
            TokenTone::Output,
        ];
        for dark in [false, true] {
            for theme in Theme::ALL {
                let look = AppTheme::from(ThemePalette::of(theme, dark));
                let colours: Vec<Rgba> = tones
                    .iter()
                    .map(|&tone| token_tone_color(tone, &look))
                    .collect();
                for (&tone, &colour) in tones.iter().zip(&colours) {
                    let ratio = contrast(colour, look.ink);
                    assert!(
                        ratio >= 3.0,
                        "{theme:?} dark={dark} {tone:?} contrast {ratio:.2} < 3.0"
                    );
                }
                for pair in colours.windows(2) {
                    assert_ne!(pair[0], pair[1], "{theme:?} dark={dark} duplicate tone");
                }
            }
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::{
        linux::mock_shell::{draws, runs_in_a_window},
        shell::At,
    };
    use meh_client_mock::Scenario;
    use std::prelude::v1::test;

    #[test]
    fn activity_view_lifecycle_and_thread_navigation() {
        const NAME: &str = "activity::tests::activity_view_lifecycle_and_thread_navigation";
        runs_in_a_window(NAME, Scenario::default(), async |shell, window, cx| {
            draws(2, window, cx).await;
            let thread = window
                .update(cx, |_, _, cx| match shell.read(cx).at {
                    At::Thread(thread) => thread,
                    _ => panic!("expected an open thread"),
                })
                .unwrap();

            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        let activity = shell.activity_for_test().clone();
                        assert!(!activity.read(cx).active);
                        assert!(activity.read(cx).query.is_none());

                        shell.show_activity(Asked::default(), window, cx);
                        assert_eq!(shell.at, At::Activity);
                        assert!(activity.read(cx).active);
                        assert!(activity.read(cx).query.is_some());
                    });
                })
                .unwrap();
            draws(2, window, cx).await;

            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        let activity = shell.activity_for_test().clone();
                        activity.update(cx, |view, cx| {
                            view.asks_for(|view| view.asked.set_range(Range::Month), cx);
                        });
                        assert_eq!(activity.read(cx).asked.range, Range::Month);

                        shell.go(At::Thread(thread), window, cx);
                        assert_eq!(shell.at, At::Thread(thread));
                        assert!(!activity.read(cx).active);
                        assert!(activity.read(cx).query.is_none());
                        assert_eq!(activity.read(cx).asked.range, Range::Month);

                        shell.go(At::Activity, window, cx);
                        assert_eq!(shell.at, At::Activity);
                        assert!(activity.read(cx).active);
                        assert!(activity.read(cx).query.is_some());
                        assert_eq!(activity.read(cx).asked.range, Range::Month);

                        let filtered = Asked {
                            model: Some("opus".into()),
                            ..Asked::default()
                        };
                        shell.show_activity(filtered, window, cx);
                        assert_eq!(shell.at, At::Activity);
                        assert_eq!(activity.read(cx).asked.model.as_deref(), Some("opus"));
                        assert_eq!(activity.read(cx).asked.range, Range::Month);
                        assert!(activity.read(cx).query.is_some());

                        activity.update(cx, |_, cx| {
                            cx.emit(ActivityEvent::OpenThread(thread));
                        });
                    });
                })
                .unwrap();
            draws(2, window, cx).await;

            window
                .update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        let activity = shell.activity_for_test().clone();
                        assert_eq!(shell.at, At::Thread(thread));
                        assert!(!activity.read(cx).active);
                        assert!(activity.read(cx).query.is_none());

                        shell.leave_for_switch(window, cx);
                        assert_eq!(activity.read(cx).asked.range, Range::default());
                        assert!(!activity.read(cx).active);
                        assert!(activity.read(cx).query.is_none());
                    });
                })
                .unwrap();
        });
    }
}
