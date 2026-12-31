use crate::{
    overlays::{Line, then},
    settings::{page::centred, virtual_list::LongList},
    shell::{At, Shell},
    theme::look,
    ui::{
        self, Hangs as _, Weight,
        rows::{CORNER, Head, Row, group},
    },
    ui_inspector::off,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    actions::Act,
    archived::{self, Asks, Managed},
    formatting, now_ms,
};
use meh_link::api::threads::{
    ArchivedThreads, DeleteThreads, DeleteThreadsKeepingArtifacts, ExpireThreads, LeftAlone,
    PutAwayAs,
};
use meh_proto::id::DeviceId;
use std::sync::Arc;

const SEARCH: &str = "archived threads";
const WHICH: &str = "which-threads";
const ORDER: &str = "order-of-threads";

pub struct Manages {
    pub its: Managed,
    listed: Option<Listed>,
}

struct Listed {
    all: Arc<ArchivedThreads>,
    lines: LongList,
}

impl Shell {
    pub(in crate::settings) fn arrive_at_threads_on(
        &mut self,
        id: DeviceId,
        cx: &mut Context<Self>,
    ) {
        self.follow_load(id, cx);
        self.fields.searches.remove(SEARCH);
        self.fields.manages = Some(Manages {
            its: Managed::on(id),
            listed: None,
        });
    }

    fn manages(&mut self, cx: &mut Context<Self>, does: impl FnOnce(&mut Managed)) {
        if let Some(manages) = &mut self.fields.manages {
            does(&mut manages.its);
        }
        self.follow_archived(cx);
        cx.notify();
    }

    fn turns_to_those(&mut self, which: PutAwayAs, cx: &mut Context<Self>) {
        if let Some(manages) = &mut self.fields.manages {
            manages.its.turns_to(which);
            manages.listed = None;
        }
        self.follow_archived(cx);
        cx.notify();
    }

    pub(in crate::settings) fn render_threads_on(
        &mut self,
        id: DeviceId,
        tabs: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = self.hub.read(cx).index.state.device_name(id);
        let search = self.search_for(SEARCH, "Search threads", usize::MAX, window, cx);
        if let Some(manages) = &mut self.fields.manages {
            manages.its.shows.words = search.typed;
        }
        self.follow_archived(cx);
        let shown = self.archived_shown();
        let Some(manages) = &mut self.fields.manages else {
            return Empty.into_any_element();
        };
        if shown.answer().is_none() && shown.why_not().is_some() {
            manages.its.keeps_only(&[]);
            manages.listed = None;
        }
        if let Some(all) = shown.answer() {
            let is_still = |its: &Listed| Arc::ptr_eq(&its.all, all) || its.all == *all;
            if !manages.listed.as_ref().is_some_and(is_still) {
                manages.its.keeps_only(&all.threads);
                let lines = LongList::new(all.threads.len(), usize::from(all.left_out > 0));
                let all = all.clone();
                manages.listed = Some(Listed { all, lines });
            }
        }
        let (which, first) = (manages.its.shows.which, manages.its.shows.first);
        let is_searched = !manages.its.shows.words.is_empty();
        let listed = manages.listed.as_ref();
        let has_none = listed.is_some_and(|its| its.all.threads.is_empty());
        let rows = listed.filter(|_| !has_none).map(|its| {
            let row = cx.processor(|shell: &mut Self, at, _, cx| shell.an_archived_row(at, cx));
            its.lines.render(row)
        });
        let instead = match (listed, shown.why_not()) {
            (None, Some(why)) => Some(ui::quiet(why, cx).into_any_element()),
            (Some(_), _) if has_none && is_searched => Some(ui::nothing_found(cx)),
            (Some(_), _) if has_none => {
                Some(group([Row::new(archived::says_none(which)).render(cx)]))
            }
            _ => None,
        };
        let head = Head::new("Threads")
            .below(self.at, &cx.weak_entity(), cx)
            .within(&name, At::Device(id), &cx.weak_entity(), cx)
            .render();
        let whichever = ui::select(WHICH, None, archived::name(which), &self.spots, cx)
            .aria_label(format!("Show: {}", archived::name(which)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let lines = archived::WHICH.map(|it| Line {
                    on: it == which,
                    ..Line::new(archived::name(it), move |shell, _, cx| {
                        shell.turns_to_those(it, cx);
                    })
                });
                shell.show_menu(shell.spots.menu(WHICH), lines.into(), window, cx);
            }));
        let order = ui::select(ORDER, None, archived::order(first), &self.spots, cx)
            .aria_label(format!("Order: {}", archived::order(first)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let lines = archived::ORDERS.map(|it| Line {
                    on: it == first,
                    ..Line::new(archived::order(it), move |shell, _, cx| {
                        shell.manages(cx, |its| its.shows.first = it);
                    })
                });
                shell.show_menu(shell.spots.menu(ORDER), lines.into(), window, cx);
            }));
        let field = search
            .field
            .map(|it| div().flex_1().min_w(px(220.)).child(it));
        let above = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .children(field)
            .child(whichever)
            .children((which == PutAwayAs::Archived).then_some(order));
        let top = div()
            .pt(px(28.))
            .pb(px(20.))
            .flex()
            .flex_col()
            .gap(px(24.))
            .children(tabs)
            .child(head)
            .child(above)
            .children(instead);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(centred(top).flex_none())
            .child(match rows {
                Some(rows) => rows.into_any_element(),
                None => div().flex_1().into_any_element(),
            })
            .child(self.render_what_is_picked(cx))
            .into_any_element()
    }

    fn an_archived_row(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(manages) = &self.fields.manages else {
            return Empty.into_any_element();
        };
        let Some(listed) = &manages.listed else {
            return Empty.into_any_element();
        };
        let (threads, left_out) = (&listed.all.threads, listed.all.left_out);
        let Some(its) = threads.get(at).cloned() else {
            let left_out = formatting::count(left_out as u64, "more thread");
            let left_out = ui::quiet(format!("And {left_out}"), cx);
            let left_out = left_out.px(px(16.)).pt(px(10.)).pb(px(20.));
            return centred(left_out).into_any_element();
        };
        let about = archived::about(&self.hub.read(cx).index, &its, now_ms());
        let id = SharedString::from(its.thread.to_string());
        let tick = ui::checkbox(
            id.clone(),
            its.title.clone(),
            manages.its.is_picked(its.thread),
            cx,
        )
        .on_click(cx.listener({
            let its = its.clone();
            move |shell, _, _, cx| {
                cx.stop_propagation();
                shell.manages(cx, |managed| managed.picks(&its));
            }
        }));
        let size = its.bytes.map(formatting::bytes).unwrap_or_default();
        let raised = look(cx).raise_2;
        let row = Row::new(its.title.clone())
            .detail(about)
            .lead(tick)
            .state(size, cx)
            .on_one_line()
            .id(SharedString::from(format!("row-of-{id}")))
            .render(cx)
            .cursor_pointer()
            .hover(move |style| style.bg(raised))
            .when(at == 0, |row| row.rounded_t(CORNER))
            .when(at + 1 == threads.len(), |row| row.rounded_b(CORNER))
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.manages(cx, |managed| managed.picks(&its));
            }));
        centred(div().pb(px(2.)).child(row)).into_any_element()
    }

    fn asks_to_expire_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(its) = self.fields.manages.as_ref().map(|it| &it.its) {
            let asks = its.asks_to_expire(&self.hub.read(cx).index);
            self.asks_first(asks, its.expires(), window, cx);
        }
    }

    fn asks_to_delete_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(its) = self.fields.manages.as_ref().map(|it| &it.its) else {
            return;
        };
        let index = &self.hub.read(cx).index;
        let mut asks = its.asks_to_delete(index);
        let picked = its.as_they_were();
        let (total, unkeepable) =
            meh_client::artifact_store::threads_owned_artifacts(index, picked.keys().copied());
        if total == 0 || unkeepable > 0 {
            if unkeepable > 0 {
                asks.text.push_str(&format!(
                    " {} sandboxed or grouped thread {} will also be deleted.",
                    unkeepable,
                    if unkeepable == 1 {
                        "artifact"
                    } else {
                        "artifacts"
                    }
                ));
            }
            self.asks_first(asks, its.deletes(), window, cx);
            return;
        }
        let delete_artifacts = crate::overlays::DialogOption::on(format!(
            "Also delete {} thread {}",
            total,
            if total == 1 { "artifact" } else { "artifacts" }
        ));
        let opt = delete_artifacts.clone();
        let deletes = its.deletes();
        let deletes_keeping = its.deletes_keeping_artifacts();
        let does = then(move |shell, window, cx| {
            let asked = picked.clone();
            if opt.is_on() {
                shell.does_then(deletes.clone(), window, cx, move |shell, ended, _, cx| {
                    if let Some(ended) = ended {
                        let left = ended?;
                        shell.manages(cx, |its| its.went(&asked, &left));
                    }
                    Ok(())
                });
            } else {
                shell.does_then(
                    deletes_keeping.clone(),
                    window,
                    cx,
                    move |shell, ended, _, cx| {
                        if let Some(ended) = ended {
                            let left = ended?;
                            shell.manages(cx, |its| its.went(&asked, &left));
                        }
                        Ok(())
                    },
                );
            }
        });
        self.confirm_removal(
            asks.title,
            asks.text,
            vec![],
            &asks.button,
            does,
            window,
            cx,
        );
        self.offer_option(delete_artifacts);
    }

    fn asks_first(
        &mut self,
        asks: Asks,
        act: impl Act<Answer = LeftAlone> + Clone,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let picked = self.fields.manages.as_ref();
        let asked = picked.map(|it| it.its.as_they_were()).unwrap_or_default();
        let does = then(move |shell, window, cx| {
            let asked = asked.clone();
            shell.does_then(act.clone(), window, cx, move |shell, ended, _, cx| {
                if let Some(ended) = ended {
                    let left = ended?;
                    shell.manages(cx, |its| its.went(&asked, &left));
                }
                Ok(())
            });
        });
        self.confirm_removal(
            asks.title,
            asks.text,
            vec![],
            &asks.button,
            does,
            window,
            cx,
        );
    }

    fn render_what_is_picked(&self, cx: &mut Context<Self>) -> Div {
        let Some(manages) = &self.fields.manages else {
            return div();
        };
        let device = manages.its.shows.device;
        let is_busy = self.is_doing(|its: &ExpireThreads| its.device == device, cx)
            || self.is_doing(|its: &DeleteThreads| its.device == device, cx)
            || self.is_doing(
                |its: &DeleteThreadsKeepingArtifacts| its.device == device,
                cx,
            );
        let is_off = is_busy || !manages.its.has_picked();
        let button = |label: &'static str, weight| {
            ui::button(label, label, weight, cx)
                .children(off(is_off))
                .when(is_off, |button| button.opacity(0.4).cursor_default())
        };
        let deletes = button("Delete…", Weight::Quiet).when(!is_off, |button| {
            button.on_click(cx.listener(|shell, _, window, cx| {
                shell.asks_to_delete_picked(window, cx);
            }))
        });
        let expires = button("Expire…", Weight::Plain).when(!is_off, |button| {
            button.on_click(cx.listener(|shell, _, window, cx| {
                shell.asks_to_expire_picked(window, cx);
            }))
        });
        let can_expire = manages.its.shows.which == PutAwayAs::Archived;
        let line = div()
            .h(px(60.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(ui::text::CONTROL)
                    .children(manages.its.says()),
            )
            .child(deletes.when(!can_expire, |it| it.hangs_right()))
            .children(can_expire.then_some(expires));
        centred(line).flex_none()
    }
}
