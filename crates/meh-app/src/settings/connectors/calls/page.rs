use crate::{
    Confirm, Down, Up,
    rows::{CORNER, Head, Row, group, segment, segments},
    settings::{long_list::LongList, page::centred},
    shell::{At, Shell},
    ui,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    connectors::{
        self,
        calls::{self, Call},
    },
    now_ms,
};
use meh_proto::id::ConnectorId;
use std::rc::Rc;

impl Shell {
    pub fn arrive_at_calls(&mut self, cx: &mut Context<Self>) {
        let seen = &mut self.fields.connectors.calls;
        (seen.only_failed, seen.listed) = (false, None);
        seen.focus = Some(cx.focus_handle());
        self.learn_page(cx);
        self.learn_calls(cx);
    }

    pub fn list_of_calls(&self) -> Option<FocusHandle> {
        self.fields.connectors.calls.focus.clone()
    }

    pub(in crate::settings) fn render_calls_of(
        &mut self,
        id: ConnectorId,
        tabs: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let index = &self.hub.read(cx).index;
        let Some(connector) = index.state.connectors.get(&id) else {
            return Empty.into_any_element();
        };
        let it = connectors::row(index, id, connector);
        let used = self.how_much_its_used(&it);
        let its = self.fields.connectors.calls.of(id);
        let missing = its.and_then(|its| calls::whose_are_missing(index, its));
        let mut all = its.map(|its| calls::calls(index, its, now_ms()));
        let failed = all.iter().flatten();
        let failed = failed.filter(|call| call.why_it_failed.is_some()).count();
        let has_kinds = failed > 0 && all.as_ref().is_some_and(|all| all.len() > failed);
        let seen = &mut self.fields.connectors.calls;
        let only_failed = has_kinds && seen.only_failed;
        if let Some(all) = all.as_mut().filter(|_| only_failed) {
            all.retain(|call| call.why_it_failed.is_some());
        }
        let is_loading = all.is_none() && !seen.has_failed();
        let could_get_them = all.is_some();
        let all = all.unwrap_or_default();
        let lines = match &seen.listed {
            Some((before, _)) if **before == all => None,
            Some((before, lines)) => {
                let is_first = |call: &Call| before.first().is_some_and(|it| it.is_same_as(call));
                let new = all.iter().position(is_first);
                Some(match new {
                    Some(new) => LongList::with_new_above(lines, new, all.len()),
                    None => LongList::new(all.len(), 0),
                })
            }
            None => Some(LongList::new(all.len(), 0)),
        };
        if let Some(lines) = lines {
            seen.listed = Some((Rc::new(all), lines));
        }
        let listed = seen.listed.as_ref().filter(|(all, _)| !all.is_empty());

        let about = [used, missing];
        let about: Vec<_> = about.into_iter().flatten().collect();
        let head = Head::new("Calls")
            .below(self.at, &cx.weak_entity(), cx)
            .within(&it.name, At::Connector(id), &cx.weak_entity(), cx)
            .about(ui::quiet(about.join(". "), cx))
            .render();
        let kinds = has_kinds.then(|| {
            let choices = [("All", false), ("Failed", true)].map(|(words, only)| {
                let pick = move |shell: &mut Self, cx: &mut Context<Self>| {
                    let seen = &mut shell.fields.connectors.calls;
                    (seen.only_failed, seen.listed) = (only, None);
                    cx.notify();
                };
                segment(words, words, only == only_failed, cx)
                    .on_action(cx.listener(move |shell, _: &Confirm, _, cx| pick(shell, cx)))
                    .on_click(cx.listener(move |shell, _, _, cx| pick(shell, cx)))
            });
            div().flex().child(segments(choices, cx))
        });
        let nothing = listed
            .is_none()
            .then(|| match (is_loading, could_get_them) {
                (true, _) => ui::busy("Loading", cx),
                (_, true) => group([Row::new("No calls").render(cx)]),
                (_, false) => group([Row::new("Couldn't get its calls").render(cx)]),
            });
        let top = div()
            .pt(px(28.))
            .pb(px(20.))
            .flex()
            .flex_col()
            .gap(px(24.))
            .children(tabs)
            .child(head)
            .children(kinds)
            .children(nothing);
        let rows = listed.map(|(_, lines)| {
            lines.render(cx.processor(|shell: &mut Self, at, _, cx| shell.a_listed_call(at, cx)))
        });
        let focus = self.fields.connectors.calls.focus.clone();
        div()
            .key_context("List")
            .when_some(focus, |page, focus| page.track_focus(&focus))
            .size_full()
            .flex()
            .flex_col()
            .on_action(cx.listener(|shell, _: &Up, window, cx| shell.step_in_calls(-1, window, cx)))
            .on_action(
                cx.listener(|shell, _: &Down, window, cx| shell.step_in_calls(1, window, cx)),
            )
            .on_action(cx.listener(|shell, _: &Confirm, window, cx| {
                let listed = shell.fields.connectors.calls.listed.as_ref();
                let chosen = listed.and_then(|(all, lines)| all.get(lines.chosen()?));
                if let Some(thread) = chosen.map(|call| call.thread) {
                    shell.go(At::Thread(thread), window, cx);
                }
            }))
            .capture_key_down(cx.listener(|shell, event, _, cx| {
                let listed = shell.fields.connectors.calls.listed.as_ref();
                if listed.is_some_and(|(_, lines)| lines.scrolls_by_page(event)) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(centred(top).flex_none())
            .children(rows)
            .into_any_element()
    }

    fn step_in_calls(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.point_top(window, cx);
        if let Some((_, lines)) = &mut self.fields.connectors.calls.listed {
            lines.step(by);
            cx.notify();
        }
    }

    fn a_listed_call(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let listed = self.fields.connectors.calls.listed.as_ref();
        let Some((all, lines)) = listed.filter(|(all, _)| at < all.len()) else {
            return Empty.into_any_element();
        };
        let is_last = at + 1 == all.len();
        let is_chosen = Some(lines.chosen() == Some(at));
        let row = self.a_call_row(at, &all[at], is_chosen, cx);
        let row = row
            .when(at == 0, |row| row.rounded_t(CORNER))
            .when(is_last, |row| row.rounded_b(CORNER));
        let below = if is_last { px(48.) } else { px(2.) };
        centred(div().pb(below).child(row)).into_any_element()
    }
}
