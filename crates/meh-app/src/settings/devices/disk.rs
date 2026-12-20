use crate::{
    look::{look, mix},
    rows::{Row, panel, section, section_with},
    shell::{At, Shell},
    ui,
};
use gpui_kit::*;
use meh_client::{
    disk::{self, Big, CleanedUp, Freed, Gone, Part},
    words::bytes,
};
use meh_link::load::LoadReport;
use meh_proto::id::{DeviceId, ThreadId};

const BAR: f32 = 12.;
const TALLEST: f32 = 56.;
const SMALLEST: f32 = 3.;

fn shade(at: usize, parts: usize, cx: &App) -> Rgba {
    let look = look(cx);
    let last = parts.saturating_sub(1).max(1);
    mix(look.text, look.bar, at as f32 / last as f32)
}

impl Shell {
    pub(super) fn render_disk(&self, id: DeviceId, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let Some(report) = hub.loads.of(id).filter(|it| disk::is_measured(it)) else {
            return vec![];
        };
        let now_ms = meh_client::now_ms();
        let name_of = |id: &str| self.extension_name(id, cx);
        let parts = disk::parts(report, name_of);
        let biggest = disk::biggest(&hub.index, report, now_ms);
        let cleaned = disk::cleaned_up(&hub.index, report, name_of, now_ms);
        let left = format!(
            "{} left of {}",
            report.load.disk_left(),
            report.load.disk_in_all()
        );
        let bar = self.disk_bar(report, &parts, cx);
        let mut sections = vec![section_with("Disk", ui::quiet(left, cx), [bar])];
        if !biggest.is_empty() {
            let rows = biggest.into_iter().enumerate();
            let rows: Vec<_> = rows.map(|(at, big)| big_row(at, big, cx)).collect();
            sections.push(section("Biggest threads", rows));
        }
        sections.push(self.render_cleaned_up(cleaned, cx));
        sections
    }

    fn disk_bar(&self, report: &LoadReport, parts: &[Part], cx: &App) -> Stateful<Div> {
        let look = look(cx);
        let all_bytes = report.load.disk.all_bytes.max(1);
        let pieces = parts.iter().enumerate().map(|(at, part)| {
            let share = part.bytes as f32 / all_bytes as f32;
            div()
                .id(("part", at))
                .h_full()
                .flex_none()
                .w(relative(share))
                .min_w(px(SMALLEST))
                .bg(shade(at, parts.len(), cx))
                .tooltip(ui::tip(part.says(), &self.holes))
        });
        let bar = div()
            .w_full()
            .h(px(BAR))
            .flex()
            .gap(px(2.))
            .rounded(px(4.))
            .overflow_hidden()
            .bg(look.raise_3)
            .children(pieces);
        let key = parts.iter().enumerate().map(|(at, part)| {
            let swatch = div()
                .size(px(8.))
                .rounded(px(2.))
                .bg(shade(at, parts.len(), cx));
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(ui::CONTROL)
                .child(swatch)
                .child(part.name.clone())
                .child(ui::quiet(bytes(part.bytes), cx))
        });
        let taken = bytes(disk::temporary_bytes(report));
        let says: Vec<_> = parts.iter().map(Part::says).collect();
        panel(cx)
            .id("disk")
            .role(Role::Image)
            .aria_label(format!("{taken} of temporary work. {}", says.join(", ")))
            .flex_col()
            .items_stretch()
            .gap(px(12.))
            .py(px(14.))
            .child(number(taken, "of temporary work".to_owned(), cx))
            .child(bar)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(16.))
                    .gap_y(px(6.))
                    .children(key),
            )
    }

    fn render_cleaned_up(&self, cleaned: CleanedUp, cx: &mut Context<Self>) -> AnyElement {
        if cleaned.days.is_empty() {
            let words = format!("Nothing in the last {} days", disk::DAYS);
            return section("Cleaned up", [Row::new(words).render(cx)]);
        }
        let sums = cleaned.sums.into_iter();
        let sums = sums.map(|(count, of)| number(count, of, cx));
        let chart = panel(cx)
            .id("cleaned-up")
            .flex_col()
            .items_stretch()
            .gap(px(14.))
            .py(px(14.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(24.))
                    .gap_y(px(6.))
                    .children(sums),
            )
            .child(self.freed_by_day(&cleaned.days, cx));
        let rows = cleaned.newest.into_iter().enumerate();
        let rows = rows.map(|(at, gone)| gone_row(at, gone, cx));
        let rows: Vec<_> = std::iter::once(chart).chain(rows).collect();
        section("Cleaned up", rows)
    }

    fn freed_by_day(&self, days: &[Freed], cx: &App) -> Stateful<Div> {
        let look = look(cx);
        let most = days.iter().map(|day| day.bytes).max().unwrap_or(0).max(1);
        let columns = days.iter().enumerate().map(|(at, day)| {
            let tall = (day.bytes as f32 / most as f32 * TALLEST).max(SMALLEST);
            let bar = (day.bytes > 0).then(|| {
                let bar = div().w_full().max_w(px(24.)).h(px(tall)).rounded_t(px(3.));
                bar.bg(look.quiet)
            });
            div()
                .id(("freed", at))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_end()
                .hover(|column| column.bg(look.raise_3))
                .tooltip(ui::tip(day.words.clone(), &self.holes))
                .children(bar)
        });
        let faint = |words: String| ui::quiet(words, cx).text_size(px(12.));
        let first = format!("{} days ago", disk::DAYS - 1);
        let with_some = days.iter().filter(|day| day.bytes > 0);
        let says: Vec<_> = with_some.map(|day| day.words.as_str()).collect();
        div()
            .id("freed-by-day")
            .role(Role::Image)
            .aria_label(format!("Freed each day. {}", says.join(". ")))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .h(px(TALLEST))
                    .flex()
                    .gap(px(2.))
                    .border_b_1()
                    .border_color(look.line)
                    .children(columns),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(faint(first))
                    .child(faint("Today".to_owned())),
            )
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

fn number(count: String, of: String, cx: &App) -> Div {
    let count = div().font_weight(FontWeight::SEMIBOLD).child(count);
    let both = div().flex().items_baseline().gap(px(5.));
    both.child(count).child(ui::quiet(of, cx))
}

fn big_row(at: usize, big: Big, cx: &mut Context<Shell>) -> Stateful<Div> {
    thread_row(
        ("biggest", at),
        big.thread,
        [big.title, big.about, big.goes],
        cx,
    )
}

fn gone_row(at: usize, gone: Gone, cx: &mut Context<Shell>) -> Stateful<Div> {
    thread_row(
        ("gone", at),
        gone.thread,
        [gone.title, gone.about, gone.size],
        cx,
    )
}

fn thread_row(
    id: (&'static str, usize),
    thread: ThreadId,
    [title, about, state]: [String; 3],
    cx: &mut Context<Shell>,
) -> Stateful<Div> {
    let to = At::Thread(thread);
    Row::new(title)
        .detail(about)
        .state(state, cx)
        .opens(
            id,
            cx.listener(move |shell, _, window, cx| shell.go(to, window, cx)),
        )
        .plain()
        .render(cx)
}
