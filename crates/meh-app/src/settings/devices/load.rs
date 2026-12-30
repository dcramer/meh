use crate::{
    rows::{
        BETWEEN_ROWS, Row, chosen_segment, group, needs_you, panel, section_of, section_with,
        segments,
    },
    settings::meters::bar_on,
    shell::{At, Shell},
    theme::look,
    ui::{self, Hangs as _, Ring as _, Weight},
    ui_inspector::Named as _,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    formatting::bytes,
    load::{self, ThreadLine},
    query::Shows,
};
use meh_link::system_load::{LoadReport, ResourcePressure, SystemLoad, disk_size};
use meh_proto::id::DeviceId;
use std::time::Duration;

pub(super) const PANE: f32 = 126.;
const THREAD_ROW: f32 = 60.;
const THREAD_LINE: f32 = 20.;
const WIDEST_NAME: f32 = 54.;
const WIDEST_NUMBER: f32 = 80.;
const AGAIN: Duration = Duration::from_secs(60);

type Pane = (&'static str, Div, AnyElement);

pub(super) struct Says {
    pub percent_used: u8,
    pub number: String,
    pub whole: String,
}

pub(super) fn says(load: &SystemLoad, what: ResourcePressure) -> Says {
    let of = |name: &str, percent_used, left: String, all: String| Says {
        percent_used,
        whole: format!("{name}: {percent_used}% in use, {left} of {all} left"),
        number: left,
    };
    match what {
        ResourcePressure::Cpu => Says {
            percent_used: load.cpu_percent,
            number: format!("{}%", load.cpu_percent),
            whole: format!("CPU: {}% in use. {}", load.cpu_percent, wanted(load)),
        },
        ResourcePressure::Memory => of(
            "Memory",
            load.memory.percent_used(),
            load.memory_left(),
            load.memory_in_all(),
        ),
        ResourcePressure::Disk => of(
            "Disk",
            load.disk.percent_used(),
            load.disk_left(),
            load.disk_in_all(),
        ),
    }
}

fn wanted(load: &SystemLoad) -> String {
    let cores = meh_client::formatting::count(load.cores.into(), "core");
    format!("Load {:.0} on {cores}", load.average)
}

fn meter(load: &SystemLoad, what: ResourcePressure) -> (&'static str, &'static str, String) {
    match what {
        ResourcePressure::Cpu => ("CPU", "", wanted(load)),
        ResourcePressure::Memory => ("Memory", " left", format!("Of {}", load.memory_in_all())),
        ResourcePressure::Disk => ("Disk", " left", format!("Of {}", load.disk_in_all())),
    }
}

fn swatch(colour: Rgba) -> Div {
    div().flex_none().size(px(8.)).rounded(px(2.)).bg(colour)
}

pub(super) fn thread_list(
    list: &'static str,
    lines: Vec<ThreadLine>,
    cx: &mut Context<Shell>,
) -> Vec<Stateful<Div>> {
    let rows = lines.into_iter().enumerate().map(|(at, line)| {
        let to = At::Thread(line.thread);
        let title = div().font_weight(FontWeight::MEDIUM).truncate();
        let who = div()
            .flex_1()
            .min_w_0()
            .text_size(ui::CONTROL)
            .line_height(px(THREAD_LINE))
            .child(title.child(line.title.clone()))
            .child(ui::quiet(line.about, cx).truncate());
        let says = ui::quiet(line.says, cx).flex_none().into_any_element();
        Row::new(line.title)
            .two_lines(who, vec![says], true)
            .opens(
                (list, at),
                cx.listener(move |shell, _, window, cx| shell.go(to, window, cx)),
            )
            .render(cx)
            .h(px(THREAD_ROW))
    });
    rows.collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Numbers {
    Unknown,
    Old,
    Live,
}

impl Shell {
    pub fn follow_load(&mut self, id: DeviceId, cx: &mut Context<Self>) {
        if self.fields.meter.is_none_or(|(device, _)| device != id) {
            let opens_on = load::opens_on(&self.hub.read(cx).index.device(id));
            self.fields.meter = Some((id, opens_on));
        }
        self.fields.asks_load = Some(cx.spawn(async move |shell, cx| {
            loop {
                cx.background_executor().timer(AGAIN).await;
                let is_here = shell.update(cx, |shell, cx| {
                    let is_here = [At::Device(id), At::ThreadsOn(id)].contains(&shell.at);
                    if is_here {
                        shell.load_is_old();
                        cx.notify();
                    }
                    is_here
                });
                if !is_here.unwrap_or_default() {
                    return;
                }
            }
        }));
    }

    fn meter_of(&self, id: DeviceId) -> ResourcePressure {
        let chosen = self.fields.meter.filter(|(device, _)| *device == id);
        chosen.map_or(ResourcePressure::Memory, |(_, what)| what)
    }

    pub(super) fn render_load(&self, id: DeviceId, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let report = self.load_of(id);
        let load = load::last_load(&hub.index, id, report.here().map(|its| &**its))?.clone();
        let numbers = match hub.index.loads.contains_key(&id) {
            false => Numbers::Unknown,
            true if hub.as_of().is_some() => Numbers::Old,
            true => Numbers::Live,
        };
        let turns = (numbers == Numbers::Live).then(|| load::agents_running(&hub.index, id, &load));
        let shown = self.meter_of(id);
        let meters = [
            ResourcePressure::Cpu,
            ResourcePressure::Memory,
            ResourcePressure::Disk,
        ];
        let meters = meters.map(|what| self.meter(id, what, &load, numbers, cx));
        let card = panel(cx)
            .id("load")
            .flex_col()
            .items_stretch()
            .gap(px(0.))
            .p(px(6.))
            .child(segments(meters, cx).w_full())
            .child(self.render_pane(&report, shown, &load, numbers, cx));
        let beside = ui::quiet(turns.unwrap_or_default(), cx);
        Some(section_with("Load", beside, [card]))
    }

    fn meter(
        &self,
        id: DeviceId,
        what: ResourcePressure,
        load: &SystemLoad,
        numbers: Numbers,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let on = self.meter_of(id) == what;
        let its = self.hub.read(cx).index.device(id).into_owned();
        let (name, left, note) = meter(load, what);
        let is_known = numbers != Numbers::Unknown;
        let says = is_known.then(|| says(load, what));
        let is_short = numbers == Numbers::Live && its.is_short_of(what);
        let level = match numbers {
            Numbers::Live if is_short => look.text,
            Numbers::Live | Numbers::Old => look.quiet,
            Numbers::Unknown => look.faint,
        };
        let track = if on == look.dark {
            look.bar
        } else {
            look.raise_3
        };
        let share = says.as_ref().map_or(0, |says| says.percent_used);
        let number = says.as_ref().map(|says| format!("{}{left}", says.number));
        let dot = (is_short && what == ResourcePressure::Disk).then(|| needs_you(cx));
        let name_and_dot = div()
            .min_w(px(WIDEST_NAME))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_color(if on { look.text } else { look.quiet })
            .child(name)
            .children(dot);
        let number = div()
            .flex_1()
            .min_w(px(WIDEST_NUMBER))
            .text_right()
            .whitespace_nowrap()
            .font_weight(FontWeight::SEMIBOLD)
            .when(numbers == Numbers::Old, |it| it.text_color(look.quiet))
            .children(number);
        let note = if is_known || what != ResourcePressure::Cpu {
            note
        } else {
            String::new()
        };
        div()
            .id(name)
            .role(Role::RadioButton)
            .aria_selected(on)
            .named(name)
            .aria_description(says.map(|says| says.whole).unwrap_or_default())
            .tab_index(0)
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .px(px(11.))
            .py(px(9.))
            .rounded(px(6.))
            .text_size(ui::CONTROL)
            .line_height(px(20.))
            .cursor_pointer()
            .when(on, |it| it.bg(chosen_segment(cx)))
            .hover(|style| style.text_color(look.text))
            .ring(look.focus)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_x(px(8.))
                    .child(name_and_dot)
                    .child(number),
            )
            .child(
                bar_on(track, f32::from(share) / 100., level, cx)
                    .when(numbers == Numbers::Old, |bar| bar.opacity(ui::OLD)),
            )
            .child(ui::quiet(note, cx).h(px(20.)).truncate())
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.fields.meter = Some((id, what));
                cx.notify();
            }))
    }

    fn render_pane(
        &self,
        its: &Shows<LoadReport>,
        what: ResourcePressure,
        load: &SystemLoad,
        numbers: Numbers,
        cx: &App,
    ) -> Div {
        let (title, beside, drawn) = match its.here() {
            None => {
                let why = its.why_not().unwrap_or_default();
                ("", div(), ui::quiet(why, cx).into_any_element())
            }
            Some(report) if what == ResourcePressure::Disk => self.pane_of_the_disk(report, cx),
            Some(report) => self.pane_of_a_day(what, report, load, numbers, cx),
        };
        div()
            .w_full()
            .min_w_0()
            .px(px(11.))
            .pt(px(14.))
            .pb(px(9.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .min_h(px(20.))
                    .line_height(px(20.))
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap_x(px(16.))
                    .child(ui::quiet(title, cx))
                    .child(beside.min_w_0().max_w_full()),
            )
            .child(div().h(px(PANE)).overflow_hidden().child(drawn))
    }

    fn pane_of_the_disk(&self, report: &LoadReport, cx: &App) -> Pane {
        let its = self.breakdown(report, cx);
        let used = disk_size(report.load.disk.used_bytes());
        let beside = div()
            .flex()
            .gap(px(4.))
            .text_size(ui::CONTROL)
            .child(bytes(its.bytes))
            .child(ui::quiet(format!("of {used} used"), cx));
        if its.parts.is_empty() {
            return (its.title, div(), nothing_yet(cx));
        }
        (its.title, beside, self.draw_breakdown(&its, cx))
    }

    fn pane_of_a_day(
        &self,
        what: ResourcePressure,
        report: &LoadReport,
        load: &SystemLoad,
        numbers: Numbers,
        cx: &App,
    ) -> Pane {
        const TITLE: &str = "Last 24 hours";
        let day = load::day(report, meh_client::now_ms());
        if day.iter().all(|step| step.moment.is_none()) {
            return (TITLE, div(), nothing_yet(cx));
        }
        let look = look(cx);
        let is_known = numbers != Numbers::Unknown;
        let split = load::split(report, load, what);
        let key = split.into_iter().flat_map(|its| {
            let each = [
                ("Threads", look.quiet, its.threads),
                ("Everything else", look.ring, its.others),
            ];
            each.map(|(name, colour, much)| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(ui::CONTROL)
                    .child(swatch(colour))
                    .child(name)
                    .children(is_known.then(|| ui::quiet(much, cx)))
            })
        });
        let beside = div().flex().flex_wrap().gap_x(px(16.)).children(key);
        (TITLE, beside, self.draw_day(what, load, &day, cx))
    }

    pub(super) fn render_threads(
        &self,
        id: DeviceId,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let (report, now_ms) = (self.load_of(id), meh_client::now_ms());
        let report = &**report.here()?;
        let what = self.meter_of(id);
        let most = load::most_lines(&hub.index, report, now_ms).max(1);
        let lines = load::lines(&hub.index, report, what, now_ms);
        let none = load::says_none(report, what);
        let rows = match lines.is_empty() {
            true => vec![
                panel(cx)
                    .h(px(THREAD_ROW))
                    .id("none")
                    .child(ui::quiet(none, cx)),
            ],
            false => thread_list("threads", lines, cx),
        };
        let height = most as f32 * (THREAD_ROW + BETWEEN_ROWS) - BETWEEN_ROWS;
        let rows = div().h(px(height)).child(group(rows));
        let manage = (what == ResourcePressure::Disk).then(|| {
            ui::button("manage", "Manage", Weight::Quiet, cx)
                .hangs_right()
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.go(At::ThreadsOn(id), window, cx);
                }))
        });
        let beside = div().children(manage);
        Some(section_of(load::heading(what), beside, rows))
    }
}

fn nothing_yet(cx: &App) -> AnyElement {
    ui::quiet("Not measured yet", cx).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::system_load::Capacity;
    use std::prelude::v1::test;

    #[test]
    fn a_gauge_shows_whats_used_and_says_whats_left() {
        let room = |left_bytes, all_bytes| Capacity {
            left_bytes,
            all_bytes,
        };
        let load = SystemLoad {
            cores: 16,
            cpu_percent: 98,
            average: 41.2,
            memory: room(16 << 30, 64 << 30),
            disk: room(395_000_000_000, 1_000_000_000_000),
            most_turns: 16,
        };
        let cpu = says(&load, ResourcePressure::Cpu);
        assert_eq!((cpu.percent_used, &*cpu.number), (98, "98%"));
        assert_eq!(cpu.whole, "CPU: 98% in use. Load 41 on 16 cores");
        let memory = says(&load, ResourcePressure::Memory);
        assert_eq!((memory.percent_used, &*memory.number), (75, "16 GB"));
        let disk = says(&load, ResourcePressure::Disk);
        assert_eq!(disk.whole, "Disk: 60% in use, 395 GB of 1 TB left");
    }
}
