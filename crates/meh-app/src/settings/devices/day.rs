use crate::{
    look::look,
    rows::{Row, panel, section, segment, segments},
    shell::{At, Shell},
    ui,
};
use gpui_kit::*;
use meh_client::{
    load::{self, Step},
    words::clock,
};
use meh_link::{
    api::WorkerCommand,
    load::{Load, LoadReport, Moment, memory_size},
};
use meh_proto::id::DeviceId;
use std::time::Duration;

const AGAIN: Duration = Duration::from_secs(60);
const TALLEST: f32 = 96.;
const LABEL: f32 = 16.;
const PARTS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Measure {
    #[default]
    Memory,
    Cpu,
}

impl Measure {
    fn name(self) -> &'static str {
        match self {
            Self::Memory => "Memory",
            Self::Cpu => "CPU",
        }
    }

    fn shares(self, moment: &Moment, load: &Load) -> (f32, f32) {
        let of_memory = |bytes: u64| bytes as f32 / load.memory.all_bytes.max(1) as f32;
        match self {
            Self::Cpu => (0., f32::from(moment.cpu_percent) / 100.),
            Self::Memory => {
                let others = moment.memory_bytes.saturating_sub(moment.threads_bytes);
                (of_memory(moment.threads_bytes), of_memory(others))
            }
        }
    }

    fn says(self, moment: &Moment) -> String {
        match self {
            Self::Cpu => format!("{}%", moment.cpu_percent),
            Self::Memory => {
                let others = moment.memory_bytes.saturating_sub(moment.threads_bytes);
                let (threads, others) = (memory_size(moment.threads_bytes), memory_size(others));
                format!("Threads {threads}, everything else {others}")
            }
        }
    }

    fn scale(self, load: &Load) -> [String; 3] {
        match self {
            Self::Cpu => ["100%".into(), "50%".into(), "0".into()],
            Self::Memory => {
                let half = memory_size(load.memory.all_bytes.next_multiple_of(1 << 30) / 2);
                [load.memory_in_all(), half, "0".into()]
            }
        }
    }

    fn told(self, day: &[Step]) -> String {
        let moments = day.iter().filter_map(|step| step.moment);
        let most = match self {
            Self::Cpu => moments.max_by_key(|it| it.cpu_percent),
            Self::Memory => moments.max_by_key(|it| it.memory_bytes),
        };
        let name = self.name();
        let most = most.map(|it| format!(". Most at {}: {}", clock(it.at_ms), self.says(&it)));
        format!("{name} over 24 hours{}", most.unwrap_or_default())
    }
}

impl Shell {
    pub fn ask_load(&mut self, id: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        self.fields.asks_load = Some(cx.spawn_in(window, async move |shell, cx| {
            loop {
                let asked = shell.update_in(cx, |shell, window, cx| {
                    let is_there = shell.at == At::Device(id);
                    let link = shell.link(cx).filter(|_| is_there);
                    if let Some(link) = link {
                        let asked = link.ask_worker::<LoadReport>(id, WorkerCommand::Load);
                        shell.ask_either(asked, window, cx, move |shell, report, _, _| {
                            if let Ok(report) = report {
                                shell.fields.load_reports.insert(id, report);
                            }
                        });
                    }
                    is_there
                });
                if !asked.unwrap_or(false) {
                    return;
                }
                cx.background_executor().timer(AGAIN).await;
            }
        }));
    }

    pub(super) fn render_day(
        &self,
        id: DeviceId,
        load: &Load,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let report = self.fields.load_reports.get(&id)?;
        let day = load::day(report, meh_client::now_ms());
        day.iter().find(|step| step.moment.is_some())?;
        let shown = self.fields.measure;
        let choices = [Measure::Memory, Measure::Cpu].map(|one| {
            segment(one.name(), one.name(), one == shown, cx).on_click(cx.listener(
                move |shell, _, _, cx| {
                    shell.fields.measure = one;
                    cx.notify();
                },
            ))
        });
        let look = look(cx);
        let key = [("Threads", look.quiet), ("Everything else", look.bar)].map(|(name, colour)| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().size(px(8.)).rounded(px(2.)).bg(colour))
                .child(ui::quiet(name, cx).text_size(px(12.)))
        });
        let key = (shown == Measure::Memory).then_some(key);
        let key = div()
            .flex()
            .flex_wrap()
            .gap_x(px(14.))
            .children(key.into_iter().flatten());
        let head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(segments(choices, cx))
            .child(key);
        let chart = panel(cx)
            .id("day")
            .flex_col()
            .items_stretch()
            .gap(px(14.))
            .py(px(14.))
            .child(head)
            .child(self.render_steps(shown, load, &day, cx));
        Some(chart)
    }

    fn render_steps(&self, shown: Measure, load: &Load, day: &[Step], cx: &App) -> AnyElement {
        let look = look(cx);
        let faint = |words: String| {
            ui::quiet(words, cx)
                .text_size(px(12.))
                .line_height(px(LABEL))
        };
        let marks = [0., TALLEST / 2., TALLEST];
        let scale = shown.scale(load).into_iter().zip(marks);
        let scale = scale.map(|(words, top)| faint(words).absolute().right_0().top(px(top)));
        let lines = marks.map(|top| {
            let line = div().absolute().left_0().right_0().h(px(1.)).bg(look.line);
            line.top(px(top))
        });
        let columns = day.iter().enumerate().map(|(at, step)| {
            let column = div()
                .id(("step", at))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .justify_end()
                .gap(px(1.));
            let Some(moment) = &step.moment else {
                return column;
            };
            let (threads, others) = shown.shares(moment, load);
            let part = |share: f32, colour| {
                let tall = (share * TALLEST).round();
                (tall >= 1.).then(|| div().w_full().h(px(tall)).flex_none().bg(colour))
            };
            let words = format!("{}: {}", clock(step.at_ms), shown.says(moment));
            column
                .hover(|column| column.bg(look.raise_3))
                .tooltip(ui::tip(words, &self.holes))
                .children(part(others, look.bar))
                .children(part(threads, look.quiet))
        });
        let times = day.iter().step_by(day.len() / PARTS).enumerate();
        let times = times.map(|(part, step)| {
            let is_last = part + 1 == PARTS;
            let time = div().flex_1().min_w_0().flex().justify_between();
            time.child(faint(clock(step.at_ms)))
                .children(is_last.then(|| faint("Now".into())))
        });
        div()
            .id("steps")
            .role(Role::Image)
            .aria_label(shown.told(day))
            .w_full()
            .flex()
            .gap(px(8.))
            .child(div().relative().flex_none().w(px(44.)).children(scale))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .relative()
                            .mt(px(LABEL / 2.))
                            .h(px(TALLEST))
                            .children(lines)
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_end()
                                    .gap(px(1.))
                                    .children(columns),
                            ),
                    )
                    .child(div().flex().children(times)),
            )
            .into_any_element()
    }

    pub(super) fn render_heaviest(
        &self,
        id: DeviceId,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let load = index.loads.get(&id)?;
        let report = self.fields.load_reports.get(&id)?;
        let threads = load::heaviest(index, load, report);
        let rows = threads.into_iter().enumerate().map(|(at, heavy)| {
            let to = At::Thread(heavy.thread);
            Row::new(heavy.title)
                .detail(heavy.about)
                .state(heavy.uses, cx)
                .opens(
                    ("heavy", at),
                    cx.listener(move |shell, _, window, cx| shell.go(to, window, cx)),
                )
                .plain()
                .render(cx)
        });
        let rows: Vec<_> = rows.collect();
        (!rows.is_empty()).then(|| section("Threads that use the most", rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::load::Room;
    use std::prelude::v1::test;

    #[test]
    fn memory_is_split_into_threads_and_everything_else() {
        let load = Load {
            memory: Room {
                left_bytes: 0,
                all_bytes: 64 << 30,
            },
            ..Load::default()
        };
        let moment = Moment {
            at_ms: 0,
            cpu_percent: 25,
            memory_bytes: 48 << 30,
            threads_bytes: 32 << 30,
        };
        assert_eq!(Measure::Memory.shares(&moment, &load), (0.5, 0.25));
        assert_eq!(Measure::Cpu.shares(&moment, &load), (0., 0.25));
        let says = Measure::Memory.says(&moment);
        assert_eq!(says, "Threads 32 GB, everything else 16 GB");
        assert_eq!(Measure::Memory.scale(&load), ["64 GB", "32 GB", "0"]);
    }
}
