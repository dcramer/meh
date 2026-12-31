use super::load::PANE;
use crate::{chart_marks, shell::Shell, theme::look, ui};
use gpui_kit::*;
use meh_client::{formatting::clock, load::Step};
use meh_link::system_load::{LoadSample, ResourcePressure, SystemLoad, memory_size};

const LABEL: f32 = 16.;
const ABOVE_TIMES: f32 = 6.;
const TALLEST: f32 = PANE - LABEL / 2. - ABOVE_TIMES - LABEL;
const PARTS: usize = 4;

fn shares(what: ResourcePressure, moment: &LoadSample, load: &SystemLoad) -> (f32, f32) {
    let of_memory = |bytes: u64| bytes as f32 / load.memory.all_bytes.max(1) as f32;
    match what {
        ResourcePressure::Memory => {
            let others = moment.memory_bytes.saturating_sub(moment.threads_bytes);
            (of_memory(moment.threads_bytes), of_memory(others))
        }
        ResourcePressure::Cpu | ResourcePressure::Disk => {
            let threads = moment.threads_cpu_percent.unwrap_or(0);
            let others = moment.cpu_percent.saturating_sub(threads);
            (f32::from(threads) / 100., f32::from(others) / 100.)
        }
    }
}

fn says(what: ResourcePressure, moment: &LoadSample) -> String {
    let split =
        |threads: String, others: String| format!("Threads {threads}, everything else {others}");
    match (what, moment.threads_cpu_percent) {
        (ResourcePressure::Memory, _) => {
            let others = moment.memory_bytes.saturating_sub(moment.threads_bytes);
            split(memory_size(moment.threads_bytes), memory_size(others))
        }
        (_, None) => format!("{}%", moment.cpu_percent),
        (_, Some(threads)) => {
            let others = moment.cpu_percent.saturating_sub(threads);
            split(format!("{threads}%"), format!("{others}%"))
        }
    }
}

fn scale(what: ResourcePressure, load: &SystemLoad) -> [String; 3] {
    match what {
        ResourcePressure::Memory => {
            let half = memory_size(load.memory.all_bytes.next_multiple_of(1 << 30) / 2);
            [load.memory_in_all(), half, "0".into()]
        }
        ResourcePressure::Cpu | ResourcePressure::Disk => ["100%".into(), "50%".into(), "0".into()],
    }
}

fn told(what: ResourcePressure, day: &[Step]) -> String {
    let moments = day.iter().filter_map(|step| step.moment);
    let (name, most) = match what {
        ResourcePressure::Memory => ("Memory", moments.max_by_key(|it| it.memory_bytes)),
        ResourcePressure::Cpu | ResourcePressure::Disk => {
            ("CPU", moments.max_by_key(|it| it.cpu_percent))
        }
    };
    let most = most.map(|it| format!(". Most at {}: {}", clock(it.at_ms), says(what, &it)));
    format!("{name} over 24 hours{}", most.unwrap_or_default())
}

impl Shell {
    pub(super) fn draw_day(
        &self,
        what: ResourcePressure,
        load: &SystemLoad,
        day: &[Step],
        cx: &App,
    ) -> AnyElement {
        let look = look(cx);
        let faint = |words: String| {
            ui::quiet(words, cx)
                .text_size(ui::text::NOTE)
                .line_height(px(LABEL))
        };
        let marks = [0., TALLEST / 2., TALLEST];
        let scale = scale(what, load).into_iter().zip(marks);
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
            let (threads, others) = shares(what, moment, load);
            let part = |share: f32, colour| {
                let tall = (share * TALLEST).round();
                (tall >= 1.).then(|| {
                    div()
                        .w_full()
                        .h(px(tall.max(chart_marks::STEP)))
                        .flex_none()
                        .child(chart_marks::vertical_bar(colour))
                })
            };
            let words = format!("{}: {}", clock(step.at_ms), says(what, moment));
            column
                .hover(|column| column.bg(look.raise_3))
                .tooltip(ui::tip(words, &self.holes))
                .children(part(others, look.ring))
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
            .aria_label(told(what, day))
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
                    .gap(px(ABOVE_TIMES))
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::system_load::Capacity;
    use std::prelude::v1::test;

    #[test]
    fn whats_used_is_split_into_threads_and_everything_else() {
        let load = SystemLoad {
            memory: Capacity {
                left_bytes: 0,
                all_bytes: 64 << 30,
            },
            ..SystemLoad::default()
        };
        let mut moment = LoadSample {
            at_ms: 0,
            cpu_percent: 25,
            threads_cpu_percent: None,
            memory_bytes: 48 << 30,
            threads_bytes: 32 << 30,
        };
        assert_eq!(
            shares(ResourcePressure::Memory, &moment, &load),
            (0.5, 0.25)
        );
        assert_eq!(shares(ResourcePressure::Cpu, &moment, &load), (0., 0.25));
        let memory = says(ResourcePressure::Memory, &moment);
        assert_eq!(memory, "Threads 32 GB, everything else 16 GB");
        assert_eq!(
            scale(ResourcePressure::Memory, &load),
            ["64 GB", "32 GB", "0"]
        );
        assert_eq!(says(ResourcePressure::Cpu, &moment), "25%");
        moment.threads_cpu_percent = Some(20);
        assert_eq!(shares(ResourcePressure::Cpu, &moment, &load), (0.2, 0.05));
        let cpu = says(ResourcePressure::Cpu, &moment);
        assert_eq!(cpu, "Threads 20%, everything else 5%");
    }
}
