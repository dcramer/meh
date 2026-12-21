use super::load::{PANE, thread_list};
use crate::{
    look::look,
    rows::{Row, section_with},
    shell::{At, Shell},
    ui,
};
use gpui_kit::*;
use meh_client::{
    disk::{self, Breakdown, NAMED},
    words::bytes,
};
use meh_link::load::LoadReport;
use meh_proto::id::DeviceId;

const LINE: f32 = PANE / (NAMED + 1) as f32;
const NAMES: f32 = 104.;
const SIZES: f32 = 64.;
const BAR: f32 = 8.;
const SMALLEST: f32 = 3.;

impl Shell {
    pub(super) fn breakdown(&self, report: &LoadReport, cx: &App) -> Breakdown {
        disk::breakdown(report, |id| self.extension_name(id, cx))
    }

    pub(super) fn draw_breakdown(&self, its: &Breakdown, cx: &App) -> AnyElement {
        let look = look(cx);
        let lines = its.parts.iter().enumerate().map(|(at, part)| {
            let share = part.bytes as f32 / its.bytes.max(1) as f32;
            let bar = div()
                .h(px(BAR))
                .w(relative(share))
                .min_w(px(SMALLEST))
                .rounded(px(2.))
                .bg(look.quiet);
            let name = div().flex_none().w(px(NAMES)).truncate();
            let size = ui::quiet(bytes(part.bytes), cx).flex_none().w(px(SIZES));
            div()
                .id(("part", at))
                .h(px(LINE))
                .flex()
                .items_center()
                .gap(px(12.))
                .text_size(ui::CONTROL)
                .tooltip(ui::tip(part.holds.clone(), &self.holes))
                .child(name.child(part.name.clone()))
                .child(div().flex_1().min_w_0().child(bar))
                .child(size.text_right())
        });
        let says: Vec<_> = its.parts.iter().map(|part| part.says()).collect();
        div()
            .id("parts")
            .role(Role::Image)
            .aria_label(format!("{}: {}", its.title, says.join(", ")))
            .flex()
            .flex_col()
            .children(lines)
            .into_any_element()
    }

    pub(super) fn render_cleaned_up(
        &self,
        id: DeviceId,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let report = hub.load(id).answer?;
        let name_of = |id: &str| self.extension_name(id, cx);
        let its = disk::cleaned_up(&hub.index, &report, name_of, meh_client::now_ms())?;
        let freed = ui::quiet(its.freed, cx);
        let rows = thread_list("cleaned-up", its.newest, cx);
        Some(section_with("Cleaned up", freed, rows))
    }

    pub(in crate::settings) fn temporary_work_rows(
        &self,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let devices = disk::on_devices(&self.hub.read(cx).index).into_iter();
        let rows = devices.enumerate().map(|(at, (id, name, taken))| {
            Row::new(name)
                .state(taken, cx)
                .opens(
                    ("taken", at),
                    cx.listener(move |shell, _, window, cx| shell.go(At::Device(id), window, cx)),
                )
                .plain()
                .render(cx)
        });
        rows.collect()
    }
}
