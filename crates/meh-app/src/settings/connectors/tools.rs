mod page;

use crate::{
    Confirm,
    look::look,
    names::Named as _,
    rows::{Row, panel, section, section_with},
    shell::{At, Shell},
    ui::{self, Lit as _, Ring as _, mono},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    connectors::{
        self, Row as Connector, calls,
        tools::{Details, Only, Taken, Tool, Tools},
    },
    find::is_many,
    words,
};
use meh_link::{
    api::{connectors::ConnectorPage, tools::ConnectorTools},
    shared::Whose,
};
use std::{rc::Rc, sync::Arc};

const LINE: f32 = 1.45;

#[derive(Default)]
pub(super) struct Seen {
    known: Option<(Arc<ConnectorTools>, Rc<Tools>)>,
    opened: Option<usize>,
    only: Only,
    listed: Option<page::Listed>,
}

impl Seen {
    pub(super) fn start_over(self) -> Self {
        Self {
            known: self.known,
            ..Self::default()
        }
    }

    fn follow(&mut self, its: Option<Arc<ConnectorTools>>) {
        let before = self.known.as_ref().map(|(its, _)| its);
        let is_same = match (before, &its) {
            (Some(before), Some(now)) => Arc::ptr_eq(before, now),
            (None, None) => true,
            _ => false,
        };
        if !is_same {
            self.opened = None;
            self.known = its.map(|its| {
                let tools = Rc::new(Tools::from(&*its));
                (its, tools)
            });
        }
    }

    fn of(&self, page: &ConnectorPage) -> Rc<Tools> {
        let known = self.known.as_ref().filter(|(_, its)| its.are_of(page));
        known.map_or_else(|| Rc::new(Tools::named(page)), |(_, its)| its.clone())
    }

    fn turn(&mut self, at: usize) {
        let before = self.opened;
        self.opened = (before != Some(at)).then_some(at);
        if let Some(listed) = &self.listed {
            for at in before.into_iter().chain([at]) {
                listed.is_another_height(at);
            }
        }
    }
}

impl Shell {
    pub(in crate::settings) fn follow_tools(&mut self, id: Whose, cx: &mut Context<Self>) {
        let its = self.hub.update(cx, |hub, _| {
            hub.board.wants_connector_tools(id);
            hub.board.connector_tools(id)
        });
        self.fields.connectors.tools.follow(its);
    }

    pub(in crate::settings) fn what_it_brings(
        &self,
        it: &Connector,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = self.hub.read(cx).connector(it.id);
        let page = page.filter(|_| it.has_answered)?;
        let tools = self.fields.connectors.tools.of(&page);
        let index = &self.hub.read(cx).index;
        let is_said_above = calls::are_known(index, it.id);
        let called = (!is_said_above).then(|| connectors::used(&page));
        Some(match tools.count() {
            0 => section("What it brings", [Row::new("No tools").render(cx)]),
            count if is_many(count) => {
                let can_change = match tools.that_can_change() {
                    0 => None,
                    1 => Some("1 says it can change things".to_owned()),
                    its => Some(format!("{its} say they can change things")),
                };
                let about = can_change.into_iter().chain(called).collect::<Vec<_>>();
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
                    .map(|(at, tool)| self.a_tool_row(at, tool, &it.name, None, cx))
                    .collect();
                let called = div().children(called.map(|called| ui::quiet(called, cx)));
                section_with("Tools", called, rows)
            }
        })
    }

    fn a_tool_row(
        &self,
        at: usize,
        tool: &Tool,
        server: &str,
        is_chosen: Option<bool>,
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
            shell.fields.connectors.tools.turn(at);
            cx.notify();
        };
        let head = head
            .role(Role::Button)
            .named(tool.name.clone())
            .aria_expanded(is_open)
            .when(is_chosen.is_none(), |head| head.tab_index(0))
            .relative()
            .cursor_pointer()
            .rounded(px(10.))
            .ring(look.focus)
            .child(ui::icon(chevron).text_color(look.faint))
            .on_action(cx.listener(move |shell, _: &Confirm, _, cx| turn(shell, cx)))
            .on_click(cx.listener(move |shell, _, _, cx| turn(shell, cx)));
        let chosen = is_chosen.unwrap_or_default().then_some(look.raise_3);
        row.when(!is_open || chosen.is_some(), |row| {
            row.lit(chosen, look.raise_2)
        })
        .child(head)
        .when(is_open, |row| {
            row.child(render_details(details, server, cx))
        })
    }
}

fn render_details(its: &Details, server: &str, cx: &App) -> Div {
    let look = look(cx);
    let about = (!its.about.is_empty()).then(|| {
        let about = div().text_size(ui::CONTROL).child(its.about.clone());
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
