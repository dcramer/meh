mod page;

use crate::{
    Confirm,
    look::look,
    names::Named as _,
    rows::{Row, panel, section_with},
    settings::long_list::LongList,
    shell::{At, Shell},
    ui::{self, Lit as _, Ring as _, mono},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    connectors::{
        self, Row as Connector,
        calls::{self, Call, Called, FEW},
    },
    now_ms,
};
use std::rc::Rc;

#[derive(Default)]
pub(super) struct Seen {
    only_failed: bool,
    listed: Option<(Rc<Vec<Call>>, LongList)>,
    focus: Option<FocusHandle>,
}

impl Shell {
    fn how_much_its_used(&self, it: &Connector, cx: &App) -> Option<String> {
        let page = self.hub.read(cx).connector(it.id);
        let page = page.filter(|_| it.has_answered)?;
        Some(connectors::used(&page))
    }

    pub(in crate::settings) fn recent_calls(
        &self,
        it: &Connector,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        if !calls::are_known(index, it.id) {
            return None;
        }
        if Called::so_far(index, it.id).is_nothing() {
            if !it.has_answered {
                return None;
            }
            let never = Row::new("Not called yet").render(cx);
            return Some(section_with("Calls", div(), [never]));
        }
        let seen = self.hub.read(cx).recent_calls(it.id);
        let used = self.how_much_its_used(it, cx).unwrap_or_default();
        let used = ui::quiet(used, cx).into_any_element();
        let Some(its) = seen.answer.as_deref() else {
            return Some(match self.hub.read(cx).why_not(&seen.is) {
                Some(why) => {
                    let why = Row::new("").detail(why).render(cx);
                    section_with("Calls", used, [why])
                }
                None => section_with("Calls", ui::busy("Loading", cx), []),
            });
        };
        let mut all = calls::calls(index, its, now_ms());
        let has_more = all.len() > FEW;
        all.truncate(FEW);
        let missing = calls::whose_are_missing(index, its);
        let rows = all.iter().enumerate();
        let mut rows: Vec<_> = rows
            .map(|(at, call)| self.a_call_row(at, call, None, cx))
            .collect();
        if has_more {
            let to = At::ConnectorCalls(it.id);
            let go = cx.listener(move |shell, _, window, cx| shell.go(to, window, cx));
            let more = Row::new("All calls").opens("calls", go).plain();
            rows.push(more.render(cx));
        }
        rows.extend(missing.map(|words| Row::new("").detail(words).render(cx)));
        Some(section_with("Calls", used, rows))
    }

    fn a_call_row(
        &self,
        at: usize,
        call: &Call,
        is_chosen: Option<bool>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let to = call.thread.map(At::Thread);
        let why = call.why_it_failed.as_ref().map(|why| {
            let mark = ui::icon("x").size(px(13.)).mt(px(3.));
            div()
                .w_full()
                .min_w_0()
                .flex()
                .gap(px(6.))
                .child(mark.text_color(look.failed))
                .child(ui::quiet(why.clone(), cx).min_w_0())
        });
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(mono(call.tool.clone()).w_full().truncate())
            .child(ui::quiet(call.title.clone(), cx).w_full().truncate())
            .children(why);
        let ends = [&call.took, &call.when].map(|words| ui::quiet(words.clone(), cx).flex_none());
        let chosen = is_chosen.unwrap_or_default().then_some(look.raise_3);
        let row = panel(cx)
            .id(("call", at))
            .named(format!("{}, {}", call.tool, call.title))
            .flex_nowrap()
            .items_start()
            .relative()
            .child(words)
            .children(ends);
        let Some(to) = to else {
            return row.when_some(chosen, Styled::bg);
        };
        let row = row
            .role(Role::Button)
            .cursor_pointer()
            .ring(look.focus)
            .lit(chosen, look.raise_2)
            .on_action(cx.listener(move |shell, _: &Confirm, window, cx| shell.go(to, window, cx)))
            .on_click(cx.listener(move |shell, _, window, cx| shell.go(to, window, cx)));
        match is_chosen {
            None => row.tab_index(0),
            Some(_) => row,
        }
    }
}
