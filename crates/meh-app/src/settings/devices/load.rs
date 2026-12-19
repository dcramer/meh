use crate::{
    look::look,
    rows::{needs_you, panel, section, section_with},
    settings::meters::bar,
    shell::Shell,
    ui,
};
use gpui_kit::*;
use meh_link::{
    api::WorkerInfo,
    load::{Load, Short, disk_size},
};
use meh_proto::id::DeviceId;

pub(super) struct Says {
    pub percent_used: u8,
    pub number: String,
    pub whole: String,
}

pub(super) fn says(load: &Load, what: Short) -> Says {
    let of = |name: &str, percent_used, left: String, all: String| Says {
        percent_used,
        whole: format!("{name}: {percent_used}% in use, {left} of {all} left"),
        number: left,
    };
    match what {
        Short::Cpu => Says {
            percent_used: load.cpu_percent,
            number: format!("{}%", load.cpu_percent),
            whole: format!("CPU: {}% in use. {}", load.cpu_percent, wanted(load)),
        },
        Short::Memory => of(
            "Memory",
            load.memory.percent_used(),
            load.memory_left(),
            load.memory_in_all(),
        ),
        Short::Disk => of(
            "Disk",
            load.disk.percent_used(),
            load.disk_left(),
            load.disk_in_all(),
        ),
    }
}

fn wanted(load: &Load) -> String {
    let cores = meh_client::words::count(load.cores.into(), "core");
    format!("Load {:.0} on {cores}", load.average)
}

impl Shell {
    pub(super) fn render_load(
        &self,
        id: DeviceId,
        info: &WorkerInfo,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let load = hub.loads.last_load(&hub.index, id)?.clone();
        let is_now = hub.index.loads.contains_key(&id);
        let day = self.render_day(id, &load, cx);
        if !is_now {
            return Some(section("Load", [day?]));
        }
        let threads = self.hub.read(cx).index.threads.values();
        let turns = threads.filter(|it| it.worker == id && it.summary.now().is_in_a_turn());
        let turns = format!("{} of {} agents running", turns.count(), load.most_turns);
        let meters = meters(&load, info, cx);
        let rows: Vec<_> = std::iter::once(meters).chain(day).collect();
        Some(section_with("Load", ui::quiet(turns, cx), rows))
    }
}

fn meters(load: &Load, info: &WorkerInfo, cx: &App) -> Stateful<Div> {
    let folders = match info.threads.disk_bytes {
        0 => format!("Of {}", load.disk_in_all()),
        taken => format!("Worktrees take up {}", disk_size(taken)),
    };
    let meters = [
        (Short::Cpu, "CPU", "", wanted(load)),
        (
            Short::Memory,
            "Memory",
            " left",
            format!("Of {}", load.memory_in_all()),
        ),
        (Short::Disk, "Disk", " left", folders),
    ];
    let meters = meters.map(|(what, name, left, note)| {
        let look = look(cx);
        let says = says(load, what);
        let level = match load.is_short_of(what) {
            true => look.text,
            false => look.quiet,
        };
        let has_low_disk = what == Short::Disk && load.is_short_of(what);
        let dot = has_low_disk.then(|| needs_you(cx));
        let number = div()
            .flex_none()
            .font_weight(FontWeight::SEMIBOLD)
            .child(format!("{}{left}", says.number));
        div()
            .id(name)
            .role(Role::Meter)
            .aria_label(says.whole)
            .flex_1()
            .min_w(px(170.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(ui::quiet(name, cx))
                            .children(dot),
                    )
                    .child(number),
            )
            .child(bar(f32::from(says.percent_used) / 100., level, cx))
            .child(ui::quiet(note, cx))
    });
    panel(cx)
        .id("load")
        .py(px(14.))
        .gap_x(px(24.))
        .gap_y(px(16.))
        .children(meters)
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::load::Room;
    use std::prelude::v1::test;

    #[test]
    fn a_gauge_shows_whats_used_and_says_whats_left() {
        let room = |left_bytes, all_bytes| Room {
            left_bytes,
            all_bytes,
        };
        let load = Load {
            cores: 16,
            cpu_percent: 98,
            average: 41.2,
            memory: room(16 << 30, 64 << 30),
            disk: room(395_000_000_000, 1_000_000_000_000),
            most_turns: 16,
        };
        let cpu = says(&load, Short::Cpu);
        assert_eq!((cpu.percent_used, &*cpu.number), (98, "98%"));
        assert_eq!(cpu.whole, "CPU: 98% in use. Load 41 on 16 cores");
        let memory = says(&load, Short::Memory);
        assert_eq!((memory.percent_used, &*memory.number), (75, "16 GB"));
        let disk = says(&load, Short::Disk);
        assert_eq!(disk.whole, "Disk: 60% in use, 395 GB of 1 TB left");
    }
}
