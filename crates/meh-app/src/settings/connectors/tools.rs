use crate::{
    Confirm,
    look::look,
    names::Named as _,
    rows::{Head, Row, group, panel, section, section_with, segment, segments},
    settings::search::Search,
    shell::{At, Shell},
    ui::{self, Ring as _, mono},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    connectors::{
        self, Row as Connector,
        tools::{Details, Only, Taken, Tool, Tools},
    },
    find::is_many,
    words,
};
use meh_proto::id::ConnectorId;
use std::rc::Rc;

pub const SEARCH: &str = "tools";
const LINE: f32 = 1.45;

#[derive(Default)]
pub(super) struct Seen {
    known: Option<(ConnectorId, Rc<Tools>)>,
    asking: Option<Asking>,
    opened: Option<usize>,
    only: Only,
}

struct Asking {
    connector: Connector,
    sum: String,
    has_failed: bool,
    _task: Task<()>,
}

impl Seen {
    pub(super) fn start_over(self) -> Self {
        Self {
            known: self.known,
            ..Self::default()
        }
    }

    fn of(&self, it: &Connector) -> Rc<Tools> {
        let known = self.known.as_ref();
        let known = known.filter(|(id, its)| *id == it.id && its.are_of(it));
        known.map_or_else(|| Rc::new(Tools::named(it)), |(_, its)| its.clone())
    }

    fn knows(&self, id: ConnectorId, sum: &str) -> bool {
        let known = self.known.as_ref();
        known.is_some_and(|(its, tools)| *its == id && tools.is_called(sum))
    }

    fn asked_for(&self, it: &Connector, sum: &str) -> bool {
        self.asking.as_ref().is_some_and(|asked| {
            let is_same = asked.connector.id == it.id && asked.sum == sum;
            is_same && (!asked.has_failed || asked.connector == *it)
        })
    }
}

impl Shell {
    pub fn learn_tools(&mut self, cx: &mut Context<Self>) {
        let (At::Connector(id) | At::ConnectorTools(id)) = self.at else {
            return;
        };
        let index = &self.hub.read(cx).index;
        let sum = index.connector_tools.get(&id).cloned();
        let seen = &self.fields.connectors.tools;
        let Some(sum) = sum.filter(|sum| !seen.knows(id, sum)) else {
            return;
        };
        let Some(connector) = index.state.connectors.get(&id) else {
            return;
        };
        let connector = connectors::row(index, id, connector);
        if seen.asked_for(&connector, &sum) {
            return;
        }
        let Some(link) = self.link(cx) else {
            self.fields.connectors.tools.asking = None;
            return;
        };
        let task = cx.spawn(async move |shell, cx| {
            let its = link.tools_of(id).await;
            let _ = shell.update(cx, |shell, cx| {
                let seen = &mut shell.fields.connectors.tools;
                match (its, &mut seen.asking) {
                    (Ok(its), _) => {
                        seen.known = Some((id, Rc::new(its.into())));
                        (seen.asking, seen.opened) = (None, None);
                        cx.notify();
                    }
                    (Err(_), Some(asking)) => asking.has_failed = true,
                    (Err(_), None) => {}
                }
            });
        });
        self.fields.connectors.tools.asking = Some(Asking {
            connector,
            sum,
            has_failed: false,
            _task: task,
        });
    }

    pub(super) fn what_it_brings(
        &self,
        it: &Connector,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !it.has_answered {
            return None;
        }
        let tools = self.fields.connectors.tools.of(it);
        let called = it.used.clone();
        Some(match tools.count() {
            0 => section("What it brings", [Row::new("No tools").render(cx)]),
            count if is_many(count) => {
                let can_change = match tools.that_can_change() {
                    0 => None,
                    1 => Some("1 says it can change things".to_owned()),
                    its => Some(format!("{its} say they can change things")),
                };
                let about = can_change.into_iter().chain([called]).collect::<Vec<_>>();
                let id = it.id;
                let row = Row::new(words::count(count as u64, "tool"))
                    .icon("wrench", cx)
                    .detail(about.join(". "))
                    .opens(
                        "tools",
                        cx.listener(move |shell, _, window, cx| {
                            shell.go(At::ConnectorTools(id), window, cx)
                        }),
                    );
                section("What it brings", [row.render(cx)])
            }
            _ => {
                let rows = tools.all.iter().enumerate();
                let rows: Vec<_> = rows
                    .map(|(at, tool)| self.a_tool_row(at, tool, &it.name, cx))
                    .collect();
                let called = ui::quiet(called, cx);
                section_with("Tools", called, rows)
            }
        })
    }

    pub fn render_tools_of(
        &mut self,
        id: ConnectorId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let index = &self.hub.read(cx).index;
        let Some(connector) = index.state.connectors.get(&id) else {
            return vec![];
        };
        let it = connectors::row(index, id, connector);
        let tools = self.fields.connectors.tools.of(&it);
        let kinds = tools.kinds();
        let only = Some(self.fields.connectors.tools.only);
        let only = only.filter(|only| kinds.contains(only)).unwrap_or_default();
        let search = self.search_for(SEARCH, "Search tools", tools.count(), window, cx);
        let found = tools.all.iter().enumerate().filter(|(_, tool)| {
            let about = tool.details.as_ref().map(|its| &*its.about);
            tool.is(only) && search.finds(&tool.name, &[about])
        });
        let rows: Vec<_> = found
            .map(|(at, tool)| self.a_tool_row(at, tool, &it.name, cx))
            .collect();
        let about = match tools.are_of(&it) {
            true => format!("As {} describes them. {}", it.name, it.used),
            false => it.used.clone(),
        };
        let head = Head::new("Tools")
            .below(self.at, &cx.weak_entity(), cx)
            .within(&it.name, At::Connector(id), &cx.weak_entity(), cx)
            .about(ui::quiet(about, cx))
            .render();
        let mut content = vec![head];
        let kinds = (!kinds.is_empty()).then(|| {
            let choices = kinds.into_iter().map(|kind| {
                segment(kind.words(), kind.words(), kind == only, cx).on_click(cx.listener(
                    move |shell, _, _, cx| {
                        shell.fields.connectors.tools.only = kind;
                        cx.notify();
                    },
                ))
            });
            segments(choices.collect::<Vec<_>>(), cx)
        });
        let field = search
            .field
            .map(|it| div().flex_1().min_w(px(220.)).child(it));
        if field.is_some() || kinds.is_some() {
            let above = div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(12.))
                .children(field)
                .children(kinds);
            content.push(above.into_any_element());
        }
        content.push(match rows.is_empty() {
            true if tools.all.is_empty() => group([Row::new("No tools").render(cx)]),
            true => Search::nothing(cx),
            false => group(rows),
        });
        if tools.left_out > 0 {
            let left_out = words::count(tools.left_out as u64, "more tool");
            let left_out = format!("And {left_out}");
            let line = ui::quiet(left_out, cx).px(px(16.));
            content.push(line.into_any_element());
        }
        content
    }

    fn a_tool_row(
        &self,
        at: usize,
        tool: &Tool,
        server: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let details = tool.details.as_ref();
        let is_open = details.is_some() && self.fields.connectors.tools.opened == Some(at);
        let name = mono(tool.name.clone()).font_weight(FontWeight::SEMIBOLD);
        let brief = (!is_open && !tool.in_brief.is_empty()).then(|| {
            let brief = ui::quiet(tool.in_brief.clone(), cx);
            brief.line_height(relative(LINE)).truncate()
        });
        let head = div()
            .id(("tool", at))
            .w_full()
            .min_h(px(40.))
            .px(px(16.))
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(16.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(name.w_full())
                    .children(brief),
            )
            .children(tool.tag().map(|tag| ui::tag(tag, true, cx)));
        let row = panel(cx).id(("whole-tool", at)).p(px(0.)).gap(px(0.));
        let Some(details) = details else {
            return row.child(head);
        };
        let chevron = if is_open {
            "chevron-down"
        } else {
            "chevron-right"
        };
        let turn = move |shell: &mut Self, cx: &mut Context<Self>| {
            let opened = &mut shell.fields.connectors.tools.opened;
            *opened = (!is_open).then_some(at);
            cx.notify();
        };
        let head = head
            .role(Role::Button)
            .named(tool.name.clone())
            .aria_expanded(is_open)
            .tab_index(0)
            .relative()
            .cursor_pointer()
            .rounded(px(10.))
            .ring(look.focus)
            .child(ui::icon(chevron).text_color(look.faint))
            .on_action(cx.listener(move |shell, _: &Confirm, _, cx| turn(shell, cx)))
            .on_click(cx.listener(move |shell, _, _, cx| turn(shell, cx)));
        row.when(!is_open, |row| row.hover(|style| style.bg(look.raise_2)))
            .child(head)
            .when(is_open, |row| {
                row.child(render_details(details, server, cx))
            })
    }
}

fn render_details(its: &Details, server: &str, cx: &App) -> Div {
    let look = look(cx);
    let about = (!its.about.is_empty()).then(|| {
        let about = div().text_size(px(13.)).child(its.about.clone());
        about.line_height(relative(LINE))
    });
    let takes = (!its.takes.is_empty()).then(|| {
        let title = ui::label("Takes", cx);
        let all = its.takes.iter().map(|one| render_taken(one, cx));
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(8.))
            .bg(look.deep)
            .child(title)
            .children(all)
    });
    let is_shortened = its
        .is_shortened
        .then(|| ui::quiet("There's more than fits here.", cx));
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(12.))
        .px(px(16.))
        .pt(px(4.))
        .pb(px(14.))
        .child(ui::quiet(its.says(server), cx))
        .children(about)
        .children(takes)
        .children(is_shortened)
}

fn render_taken(it: &Taken, cx: &App) -> Div {
    let quiet = |words: &String| {
        (!words.is_empty()).then(|| {
            let words = ui::quiet(words.clone(), cx);
            words.line_height(relative(LINE)).min_w_0()
        })
    };
    let choices = (!it.choices.is_empty()).then(|| {
        let choices = mono(it.choices.clone()).text_color(look(cx).quiet);
        choices.line_height(relative(LINE)).min_w_0()
    });
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(1.))
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .gap_x(px(8.))
                .child(mono(it.name.clone()).min_w_0())
                .children(quiet(&it.is)),
        )
        .children(quiet(&it.about))
        .children(choices)
}
