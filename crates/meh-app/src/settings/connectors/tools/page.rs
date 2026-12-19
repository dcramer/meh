use crate::{
    Confirm, Down, Up,
    rows::{CORNER, Head, Row, group, scrolls_by_page, segment, segments},
    settings::{page::centred, search::Search},
    shell::{At, Shell},
    ui,
};
use gpui_kit::{
    component::{input::InputState, scroll::ScrollableElement as _},
    prelude::FluentBuilder as _,
    *,
};
use meh_client::{
    connectors::{
        self,
        tools::{Only, Tools},
    },
    words,
};
use meh_proto::id::ConnectorId;
use std::rc::Rc;

const SEARCH: &str = "tools";
const WORDS: &str = "Search tools";
const DRAWN_BEYOND_THE_EDGES: Pixels = px(400.);

pub(super) struct Listed {
    tools: Rc<Tools>,
    typed: String,
    only: Only,
    found: Vec<usize>,
    chosen: Option<usize>,
    drawn: ListState,
}

impl Listed {
    fn of(tools: Rc<Tools>, only: Only, search: &Search) -> Self {
        let found = tools.all.iter().enumerate().filter(|(_, tool)| {
            let about = tool.details.as_ref().map(|its| &*its.about);
            tool.is(only) && search.finds(&tool.name, &[about])
        });
        let found: Vec<_> = found.map(|(at, _)| at).collect();
        let lines = found.len() + usize::from(tools.left_out > 0);
        Self {
            tools,
            typed: search.typed.clone(),
            only,
            found,
            chosen: None,
            drawn: ListState::new(lines, ListAlignment::Top, DRAWN_BEYOND_THE_EDGES),
        }
    }

    fn is_still(&self, tools: &Rc<Tools>, only: Only, search: &Search) -> bool {
        let same_tools = Rc::ptr_eq(&self.tools, tools) || self.tools == *tools;
        same_tools && self.only == only && self.typed == search.typed
    }

    pub(super) fn is_another_height(&self, tool: usize) {
        if let Ok(row) = self.found.binary_search(&tool) {
            self.drawn.remeasure_items(row..row + 1);
        }
    }

    fn step(&mut self, by: isize) {
        let next = match self.chosen {
            None => usize::try_from(by - 1).ok(),
            Some(at) => at.checked_add_signed(by),
        };
        if let Some(next) = next.filter(|at| *at < self.found.len()) {
            self.chosen = Some(next);
            self.drawn.scroll_to_reveal_item(next);
        }
    }
}

impl Shell {
    pub fn start_searching_tools(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fields.searches.remove(SEARCH);
        self.search_for(SEARCH, WORDS, usize::MAX, window, cx);
    }

    pub fn search_of_tools(&self) -> Option<Entity<InputState>> {
        self.fields.searches.get(SEARCH).cloned()
    }

    pub(in crate::settings) fn render_tools_of(
        &mut self,
        id: ConnectorId,
        tabs: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let index = &self.hub.read(cx).index;
        let Some(connector) = index.state.connectors.get(&id) else {
            return Empty.into_any_element();
        };
        let it = connectors::row(index, id, connector);
        let tools = self.fields.connectors.tools.of(&it);
        let kinds = tools.kinds();
        let only = Some(self.fields.connectors.tools.only);
        let only = only.filter(|only| kinds.contains(only)).unwrap_or_default();
        let mut search = self.search_for(SEARCH, WORDS, tools.count(), window, cx);
        let field = search.field.take();
        let seen = &mut self.fields.connectors.tools;
        let is_still = |listed: &Listed| listed.is_still(&tools, only, &search);
        if !seen.listed.as_ref().is_some_and(is_still) {
            seen.listed = Some(Listed::of(tools.clone(), only, &search));
        }
        let listed = seen.listed.as_ref().map(|its| (&its.found, &its.drawn));
        let drawn = listed.filter(|(found, _)| !found.is_empty());
        let drawn = drawn.map(|(_, drawn)| drawn.clone());

        let about = match tools.are_of(&it) {
            true => format!("As {} describes them. {}", it.name, it.used),
            false => it.used.clone(),
        };
        let head = Head::new("Tools")
            .below(self.at, &cx.weak_entity(), cx)
            .within(&it.name, At::Connector(id), &cx.weak_entity(), cx)
            .about(ui::quiet(about, cx))
            .render();
        let kinds = (!kinds.is_empty()).then(|| {
            let choices = kinds.into_iter().map(|kind| {
                let pick = move |shell: &mut Self, cx: &mut Context<Self>| {
                    shell.fields.connectors.tools.only = kind;
                    cx.notify();
                };
                segment(kind.words(), kind.words(), kind == only, cx)
                    .on_action(cx.listener(move |shell, _: &Confirm, _, cx| pick(shell, cx)))
                    .on_click(cx.listener(move |shell, _, _, cx| pick(shell, cx)))
            });
            segments(choices.collect::<Vec<_>>(), cx)
        });
        let field = field.map(|it| div().flex_1().min_w(px(220.)).child(it));
        let above = (field.is_some() || kinds.is_some()).then(|| {
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(12.))
                .children(field)
                .children(kinds)
        });
        let nothing = drawn.is_none().then(|| match tools.all.is_empty() {
            true => group([Row::new("No tools").render(cx)]),
            false => Search::nothing(cx),
        });
        let top = div()
            .pt(px(28.))
            .pb(px(20.))
            .flex()
            .flex_col()
            .gap(px(24.))
            .children(tabs)
            .child(head)
            .children(above)
            .children(nothing);
        let rows = drawn.map(|drawn| {
            let row = cx.processor(|shell: &mut Self, at, _, cx| shell.render_listed(at, cx));
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(list(drawn.clone(), row).size_full())
                .vertical_scrollbar(&drawn)
        });
        div()
            .key_context("List")
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|shell, _: &Up, _, cx| shell.step_in_tools(-1, cx)))
            .on_action(cx.listener(|shell, _: &Down, _, cx| shell.step_in_tools(1, cx)))
            .on_action(cx.listener(|shell, _: &Confirm, _, cx| {
                let seen = &mut shell.fields.connectors.tools;
                let listed = seen.listed.as_ref();
                let chosen = listed.and_then(|its| its.found.get(its.chosen?).copied());
                if let Some(at) = chosen {
                    seen.turn(at);
                    cx.notify();
                }
            }))
            .capture_key_down(cx.listener(|shell, event, _, cx| {
                let listed = shell.fields.connectors.tools.listed.as_ref();
                if listed.is_some_and(|its| scrolls_by_page(&its.drawn, event)) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(centred(top).flex_none())
            .children(rows)
            .into_any_element()
    }

    fn step_in_tools(&mut self, by: isize, cx: &mut Context<Self>) {
        if let Some(listed) = &mut self.fields.connectors.tools.listed {
            listed.step(by);
            cx.notify();
        }
    }

    fn render_listed(&self, row: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(listed) = &self.fields.connectors.tools.listed else {
            return Empty.into_any_element();
        };
        let tools = &listed.tools;
        let is_last = row + 1 == listed.found.len() + usize::from(tools.left_out > 0);
        let content = match listed.found.get(row) {
            Some(at) => {
                let At::ConnectorTools(id) = self.at else {
                    return Empty.into_any_element();
                };
                let connectors = &self.hub.read(cx).index.state.connectors;
                let server = connectors.get(&id).map(|its| its.name.clone());
                let is_chosen = Some(listed.chosen == Some(row));
                let server = server.unwrap_or_default();
                let tool = self.a_tool_row(*at, &tools.all[*at], &server, is_chosen, cx);
                tool.when(row == 0, |tool| tool.rounded_t(CORNER))
                    .when(row + 1 == listed.found.len(), |tool| tool.rounded_b(CORNER))
                    .into_any_element()
            }
            None => {
                let left_out = words::count(tools.left_out as u64, "more tool");
                let left_out = ui::quiet(format!("And {left_out}"), cx);
                left_out.px(px(16.)).pt(px(10.)).into_any_element()
            }
        };
        let below = if is_last { px(48.) } else { px(2.) };
        centred(div().pb(below).child(content)).into_any_element()
    }
}
