mod page;

use crate::{
    Confirm,
    hub::Status,
    look::look,
    names::Named as _,
    rows::{Row, panel, section_with},
    settings::long_list::LongList,
    shell::{At, Shell},
    ui::{self, Lit as _, Ring as _, mono},
};
use gpui_kit::*;
use meh_client::{
    connectors::{
        self, Row as Connector,
        calls::{self, Call, Called, FEW},
    },
    now_ms,
};
use meh_link::{
    api::calls::{ConnectorCalls, GetConnectorCalls, MOST},
    shared::Whose,
};
use std::{rc::Rc, time::Duration};

const AT_MOST_EVERY: Duration = Duration::from_secs(1);

#[derive(Default)]
pub(super) struct Seen {
    known: Option<Known>,
    asking: Option<Asking>,
    only_failed: bool,
    listed: Option<(Rc<Vec<Call>>, LongList)>,
    focus: Option<FocusHandle>,
}

struct Known {
    of: Whose,
    most: usize,
    since: Called,
    its: ConnectorCalls,
}

struct Asking {
    of: Whose,
    most: usize,
    failed_at: Option<Called>,
    _task: Task<()>,
}

impl Seen {
    pub(super) fn start_over(self) -> Self {
        Self {
            known: self.known,
            ..Self::default()
        }
    }

    pub(super) fn may_ask_again(&mut self) {
        self.asking.take_if(|asked| asked.failed_at.is_some());
    }

    fn of(&self, id: Whose) -> Option<&ConnectorCalls> {
        let known = self.known.as_ref().filter(|known| known.of == id);
        known.map(|known| &known.its)
    }

    fn is_current(&self, id: Whose, most: usize, now: &Called) -> bool {
        let known = self.known.as_ref();
        known.is_some_and(|it| it.of == id && it.most >= most && it.since == *now)
    }

    fn has_asked(&self, id: Whose, most: usize, now: &Called) -> bool {
        self.asking.as_ref().is_some_and(|asked| {
            let covers_it = asked.of == id && asked.most >= most;
            covers_it && asked.failed_at.as_ref().is_none_or(|at| at == now)
        })
    }

    fn has_failed(&self) -> bool {
        let asking = self.asking.as_ref();
        asking.is_some_and(|asked| asked.failed_at.is_some())
    }
}

impl Shell {
    pub fn learn_calls(&mut self, cx: &mut Context<Self>) {
        let (id, most) = match self.at {
            At::ConnectorCalls(id) => (id, MOST),
            At::ConnectorTools(_) => return,
            at => match at.whose() {
                Some(id) => (id, FEW + 1),
                None => return,
            },
        };
        let hub = self.hub.read(cx);
        let seen = &self.fields.connectors.calls;
        if hub.status != Status::Online {
            self.fields.connectors.calls.asking = None;
            return;
        }
        let now = Called::so_far(&hub.index, id);
        if now.is_nothing() || seen.is_current(id, most, &now) || seen.has_asked(id, most, &now) {
            return;
        }
        let is_shown_already = seen.known.as_ref();
        let is_shown_already = is_shown_already.is_some_and(|it| it.of == id && it.most >= most);
        let task = cx.spawn(async move |shell, cx| {
            if is_shown_already {
                cx.background_executor().timer(AT_MOST_EVERY).await;
            }
            let ask = shell.update(cx, |shell, cx| {
                let since = Called::so_far(&shell.hub.read(cx).index, id);
                Some((
                    since,
                    shell.link(cx)?.ask(GetConnectorCalls {
                        connector: id,
                        most,
                    }),
                ))
            });
            let Ok(Some((since, asked))) = ask else {
                return;
            };
            let its = asked.await;
            let _ = shell.update(cx, |shell, cx| {
                let seen = &mut shell.fields.connectors.calls;
                match (its, &mut seen.asking) {
                    (Ok(its), _) => {
                        seen.known = Some(Known {
                            of: id,
                            most,
                            since,
                            its,
                        });
                        seen.asking = None;
                    }
                    (Err(_), Some(asking)) => asking.failed_at = Some(since),
                    (Err(_), None) => {}
                }
                shell.learn_calls(cx);
                cx.notify();
            });
        });
        self.fields.connectors.calls.asking = Some(Asking {
            of: id,
            most,
            failed_at: None,
            _task: task,
        });
    }

    fn how_much_its_used(&self, it: &Connector) -> Option<String> {
        let page = self.fields.connectors.page.of(it.id);
        let page = page.filter(|_| it.has_answered)?;
        Some(connectors::used(&page))
    }

    pub(in crate::settings) fn recent_calls(
        &self,
        it: &Connector,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        if !it.has_answered || !calls::are_known(index, it.id) {
            return None;
        }
        if Called::so_far(index, it.id).is_nothing() {
            let never = Row::new("Not called yet").render(cx);
            return Some(section_with("Calls", div(), [never]));
        }
        let seen = &self.fields.connectors.calls;
        let used = self.how_much_its_used(it).unwrap_or_default();
        let used = ui::quiet(used, cx).into_any_element();
        let Some(its) = seen.of(it.id) else {
            return Some(match seen.has_failed() {
                true => {
                    let failed = Row::new("Couldn't get its calls").render(cx);
                    section_with("Calls", used, [failed])
                }
                false => section_with("Calls", ui::busy("Loading", cx), []),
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
        let to = At::Thread(call.thread);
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
            .role(Role::Button)
            .named(format!("{}, {}", call.tool, call.title))
            .flex_nowrap()
            .items_start()
            .relative()
            .cursor_pointer()
            .ring(look.focus)
            .lit(chosen, look.raise_2)
            .child(words)
            .children(ends)
            .on_action(cx.listener(move |shell, _: &Confirm, window, cx| shell.go(to, window, cx)))
            .on_click(cx.listener(move |shell, _, window, cx| shell.go(to, window, cx)));
        match is_chosen {
            None => row.tab_index(0),
            Some(_) => row,
        }
    }
}
