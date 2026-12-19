use crate::{
    logos,
    look::look,
    rows::{Row, failed, panel, section_with},
    shell::Shell,
    ui::{self, mono},
};
use gpui_kit::*;
use meh_client::{
    connectors::{self, How, OnADevice, Row as Connector},
    now_ms,
};
use meh_proto::id::ConnectorId;

const BESIDE_THE_MARK: Pixels = px(36.);

pub(super) fn are_shown(it: &Connector) -> bool {
    it.wants_sign_in.is_none() && !it.way_in.needs_you
}

impl Shell {
    pub(super) fn render_on_devices(
        &self,
        it: &Connector,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !are_shown(it) {
            return None;
        }
        let its = &self.fields.connectors;
        let page = its.page.of(it.id)?;
        let is_tried = its.is_tried(it);
        let index = &self.hub.read(cx).index;
        let all = connectors::devices(index, &page, now_ms());
        let is_said_below = all.iter().any(|one| one.how == How::Failed);
        let refused = its.refused.get(&it.id).or(it.why_nobody_tried.as_ref());
        let refused = refused.filter(|_| !is_said_below && !is_tried);
        let refused = refused.map(|why| failed(why.clone(), cx).render(cx));
        let rows = all.into_iter().map(|one| self.on_a_device(one, cx));
        let rows: Vec<_> = refused.into_iter().chain(rows).collect();
        if rows.is_empty() {
            return None;
        }
        let check = self.check_button(it.id, is_tried, cx);
        Some(section_with("Devices", check, rows))
    }

    fn check_button(
        &self,
        id: ConnectorId,
        is_checking: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if is_checking {
            return ui::busy("Checking", cx);
        }
        ui::icon_button("check-again", "refresh-cw", "Check again", &self.holes, cx)
            .on_click(cx.listener(move |shell, _, window, cx| shell.check_again(id, window, cx)))
            .into_any_element()
    }

    fn on_a_device(&self, it: OnADevice, cx: &mut Context<Self>) -> Stateful<Div> {
        let row = match it.how {
            How::Failed => failed(it.name.clone(), cx),
            How::Checking => {
                let spinner = ui::spinner(key("checking", &it), &look(cx));
                Row::new(it.name.clone()).lead(spinner)
            }
            How::Works | How::NotTried => {
                let icon = logos::device(self.hub.read(cx), it.worker);
                Row::new(it.name.clone()).icon(icon, cx)
            }
        };
        let row = row.detail(it.says.clone()).state(it.when.clone(), cx);
        let row = row.on_one_line();
        let row = row.render(cx);
        match it.printed.is_empty() {
            true => row,
            false => {
                let printed = self.what_it_printed(&it, cx);
                let row = row.w_full().p(px(0.));
                panel(cx)
                    .id(key("both", &it))
                    .children([row.into_any_element(), printed.into_any_element()])
            }
        }
    }

    fn what_it_printed(&self, it: &OnADevice, cx: &mut Context<Self>) -> Div {
        let text = it.printed.clone();
        let copy = self.copy_icon(key("copy", it), "Copy", text.clone(), cx);
        let text = mono(text).line_height(relative(1.5)).flex_1().min_w_0();
        div()
            .flex_1()
            .min_w_0()
            .ml(BESIDE_THE_MARK)
            .mb(px(4.))
            .pl(px(12.))
            .pr(px(6.))
            .py(px(6.))
            .rounded(px(8.))
            .bg(look(cx).deep)
            .flex()
            .gap(px(12.))
            .child(text.py(px(4.)))
            .child(copy)
    }
}

fn key(what: &str, it: &OnADevice) -> SharedString {
    format!("{what}-{}", it.worker).into()
}
