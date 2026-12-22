use crate::{
    look::look,
    rows::{Row, failed, group, panel, section_with},
    shell::Shell,
    ui::{self, mono},
};
use gpui_kit::*;
use meh_client::{
    connectors::{self, FailedOn, Row as Connector},
    now_ms,
};

const BESIDE_THE_MARK: Pixels = px(36.);

impl Shell {
    pub(in crate::settings) fn how_it_goes(
        &self,
        it: &Connector,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if it.wants_sign_in.is_some() || it.way_in.needs_you {
            return None;
        }
        let its = &self.fields.connectors;
        let is_tried = its.is_tried(it);
        let hub = self.hub.read(cx);
        let page = self
            .page_of_connector(it.id)
            .filter(|_| it.is_on_the_device);
        let index = &hub.index;
        let all = page.map(|page| connectors::failed_on(index, &page, now_ms()));
        let all = all.unwrap_or_default();
        if !all.is_empty() {
            let rows: Vec<_> = all.into_iter().map(|one| self.failed_on(one, cx)).collect();
            let checking = is_tried.then(|| ui::busy("Checking", cx));
            return Some(section_with("Devices", div().children(checking), rows));
        }
        let row = match is_tried {
            true => Row::new("Checking").lead(ui::spinner(&look(cx))),
            false => failed(it.problem_everywhere.clone()?, cx),
        };
        Some(group([row.render(cx)]))
    }

    fn failed_on(&self, it: FailedOn, cx: &mut Context<Self>) -> Stateful<Div> {
        let row = failed(it.name.clone(), cx);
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

    fn what_it_printed(&self, it: &FailedOn, cx: &mut Context<Self>) -> Div {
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

fn key(what: &str, it: &FailedOn) -> SharedString {
    format!("{what}-{}", it.worker).into()
}
