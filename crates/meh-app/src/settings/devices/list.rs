use super::{CANT_UPDATE, joined, load::says};
use crate::{
    logos,
    look::look,
    names::Named as _,
    rows::{group, panel},
    settings::search::Search,
    shell::{At, Shell},
    ui::{self, Ring as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    devices::{self, Home, Shows},
    limits::capital,
    reach::Reach,
    words,
};
use meh_link::{
    api::devices::DeviceIs,
    load::{Load, Short},
    pairing::DeviceKind,
    place,
};
use meh_proto::{id::DeviceId, thread::State};
use std::cmp::Reverse;

const FEW: usize = 4;
const NARROW: f32 = 560.;
const SMALL: Pixels = px(12.);

#[derive(Clone, Copy)]
struct Columns {
    running: Pixels,
    cpu: Pixels,
    memory: Pixels,
    disk: Pixels,
    gap: Pixels,
    is_wide: bool,
}

impl Columns {
    fn in_a(width: f32) -> Self {
        match width < NARROW {
            true => Self {
                running: px(46.),
                cpu: px(28.),
                memory: px(46.),
                disk: px(26.),
                gap: px(10.),
                is_wide: false,
            },
            false => Self {
                running: px(48.),
                cpu: px(46.),
                memory: px(58.),
                disk: px(58.),
                gap: px(20.),
                is_wide: true,
            },
        }
    }

    fn of(self, what: Short) -> Pixels {
        match what {
            Short::Cpu => self.cpu,
            Short::Memory => self.memory,
            Short::Disk => self.disk,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Tone {
    Note,
    Short,
    NeedsYou,
    Failed,
}

#[derive(Default)]
struct Warnings(Vec<(Tone, String)>);

impl Warnings {
    fn add(&mut self, tone: Tone, words: impl Into<String>) {
        self.0.push((tone, words.into()));
    }

    fn add_shortages(&mut self, short_of: &[Short]) {
        for what in short_of {
            let tone = match what {
                Short::Disk => Tone::NeedsYou,
                Short::Memory | Short::Cpu => Tone::Short,
            };
            self.add(tone, what.words());
        }
    }

    fn add_all_of(&mut self, name: &str, others: Self) {
        for (tone, words) in others.0 {
            self.add(tone, format!("{name}: {words}"));
        }
    }

    fn worst_first(mut self) -> Option<(Tone, Vec<String>)> {
        self.0.sort_by_key(|(tone, _)| Reverse(*tone));
        let worst = self.0.first()?.0;
        Some((worst, self.0.into_iter().map(|(_, words)| words).collect()))
    }
}

struct Line {
    id: SharedString,
    name: String,
    icon: &'static str,
    beside: Vec<AnyElement>,
    warnings: Warnings,
    running: usize,
    load: Option<Load>,
    short_of: Vec<Short>,
    is_nested: bool,
    is_faint: bool,
    chevron: &'static str,
}

impl Shell {
    pub(super) fn listed_devices(&self, cx: &App) -> Vec<DeviceId> {
        let hub = self.hub.read(cx);
        let gateway = self.gateway(cx);
        let mut all: Vec<_> = hub.index.state.devices.iter().collect();
        all.retain(|(id, device)| {
            Some(**id) == gateway
                || device.kind == DeviceKind::Computer
                || hub.index.workers.contains_key(id)
        });
        all.sort_by_key(|(id, device)| (Some(**id) != gateway, device.name.to_lowercase()));
        all.into_iter().map(|(id, _)| *id).collect()
    }

    pub(super) fn device_list(
        &self,
        mut all: Vec<DeviceId>,
        search: &Search,
        width: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hub = self.hub.read(cx);
        all.retain(|id| {
            let device = &hub.index.state.devices[id];
            let tags = place::tags(&hub.index, *id);
            let tags = tags.iter().map(|tag| Some(tag.as_str()));
            let also: Vec<_> = tags.chain([device.group.as_deref()]).collect();
            search.finds(&device.name, &also)
        });
        if all.is_empty() && search.is_on() {
            return Search::nothing(cx);
        }
        let columns = Columns::in_a(width);
        let as_of = hub.as_of();
        let mut rows = vec![];
        for home in devices::by_pc(&hub.index, &all) {
            match home {
                Home::Device(id) => rows.extend(self.device_row(id, None, columns, cx)),
                Home::Pc { name, systems } => {
                    let is_open = search.is_on()
                        || (systems.len() <= FEW) != self.fields.turned.contains(&name);
                    rows.push(self.pc_row(&name, &systems, is_open, columns, cx));
                    if is_open {
                        let its = |id: &DeviceId| self.device_row(*id, Some(&name), columns, cx);
                        rows.extend(systems.iter().filter_map(its).collect::<Vec<_>>());
                    }
                }
            }
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(titles(columns, as_of, cx))
            .child(group(rows))
            .into_any_element()
    }

    fn device_row(
        &self,
        id: DeviceId,
        pc: Option<&str>,
        columns: Columns,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let hub = self.hub.read(cx);
        let device = hub.index.state.devices.get(&id)?;
        let load = hub.index.loads.get(&id).filter(|_| pc.is_none()).cloned();
        let update = self.update_of(id, cx);
        let mut warnings = self.warnings(id, cx);
        let its = hub.index.device(id);
        let short_of = match pc {
            Some(_) => vec![],
            None => its.short_of.clone(),
        };
        warnings.add_shortages(&short_of);

        let mut about = vec![];
        if self.gateway(cx) == Some(id) {
            about.push("Gateway".to_owned());
        }
        if matches!(its.is, DeviceIs::Suspended | DeviceIs::Offline) {
            about.push(devices::since_when(&its, meh_client::now_ms()));
        }
        if device.no_threads {
            about.push("Doesn't run threads".to_owned());
        }
        let about = joined(&about);
        let group = device.group.clone().map(|group| ui::tag(group, true, cx));
        let sign = self.sign(id, &update, cx);
        let sign = sign.map(|sign| {
            let keep = |_: &MouseDownEvent, _: &mut Window, cx: &mut App| cx.stop_propagation();
            div()
                .my(px(-4.))
                .mx(px(-6.))
                .on_mouse_down(MouseButton::Left, keep)
                .child(self.sign_icon(id, sign, cx))
        });
        let beside = (!about.is_empty()).then(|| small(about, cx).into_any_element());
        let beside = beside
            .into_iter()
            .chain(group.map(IntoElement::into_any_element))
            .chain(self.moves_the_gateway(id, cx))
            .chain(sign.map(IntoElement::into_any_element));

        let line = Line {
            id: format!("device-{id}").into(),
            name: pc.map_or_else(
                || device.name.clone(),
                |pc| devices::without_its_pc(&device.name, pc),
            ),
            icon: logos::device(hub, id),
            beside: beside.collect(),
            warnings,
            running: if its.is_online() {
                self.running_on(id, cx)
            } else {
                0
            },
            load,
            short_of,
            is_nested: pc.is_some(),
            is_faint: !its.is_there(),
            chevron: "chevron-right",
        };
        let open = cx.listener(move |shell, _, window, cx| shell.go(At::Device(id), window, cx));
        Some(self.line(line, columns, cx).role(Role::Link).on_click(open))
    }

    fn warnings(&self, id: DeviceId, cx: &App) -> Warnings {
        let index = &self.hub.read(cx).index;
        let update = self.update_of(id, cx);
        let mut warnings = Warnings::default();
        let its = index.device(id);
        for problem in &its.problems {
            warnings.add(Tone::Failed, capital(problem));
        }
        if self.has_failed_to_update(id, &update, cx) {
            warnings.add(Tone::Failed, self.what_it_waits_for(&update, cx));
        }
        if devices::cant_update(&update) {
            warnings.add(Tone::NeedsYou, CANT_UPDATE);
        }
        if self.gateway(cx) == Some(id) && Reach::of(index, id) == Reach::OnlyItsPc {
            warnings.add(Tone::Note, "Only reachable from this PC");
        }
        let info = index.workers.get(&id).filter(|_| its.is_there());
        if info.is_some_and(|info| info.to_stay_on.is_some()) {
            warnings.add(Tone::Note, "No autostart");
        }
        let refused = info.is_some_and(|info| info.why_no_sandboxes().is_some());
        if refused && index.state.uses_sandboxes_on(id) {
            warnings.add(Tone::Note, "Can't run sandboxes");
        }
        warnings
    }

    fn pc_row(
        &self,
        name: &str,
        systems: &[DeviceId],
        is_open: bool,
        columns: Columns,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hub = self.hub.read(cx);
        let is_kept = |id: &DeviceId| hub.prefs.awake.iter().any(|it| it.device == *id);
        let is_here = systems.iter().any(is_kept);
        let what = if is_here { "This PC" } else { "Windows PC" };
        let there = systems.iter().map(|id| hub.index.device(*id));
        let there: Vec<_> = there.filter(|its| its.is_there()).collect();
        let online = there.len();
        let all_short = [Short::Disk, Short::Memory, Short::Cpu].into_iter();
        let short_of: Vec<_> = all_short
            .filter(|what| there.iter().any(|its| its.is_short_of(*what)))
            .collect();
        let is_ready = |id: &&DeviceId| {
            let sign = self.sign(**id, &self.update_of(**id, cx), cx);
            sign.is_some_and(|sign| sign.shows == Shows::Ready)
        };
        let updates = systems.iter().filter(is_ready).count() as u64;
        let load = devices::load_of_pc(&hub.index, systems);

        let mut about = vec![what.to_owned()];
        if online < systems.len() {
            about.push(format!("{online} of {} online", systems.len()));
        }
        if updates > 0 && !is_open {
            about.push(words::count(updates, "update"));
        }
        let mut warnings = Warnings::default();
        warnings.add_shortages(&short_of);
        for id in systems.iter().filter(|_| !is_open) {
            let its = devices::without_its_pc(&hub.device_name(*id), name);
            warnings.add_all_of(&its, self.warnings(*id, cx));
        }
        let running = systems.iter().map(|id| self.running_on(*id, cx));
        let line = Line {
            id: format!("pc-{name}").into(),
            name: name.to_owned(),
            icon: "system-windows",
            beside: vec![small(about.join(", "), cx).into_any_element()],
            warnings,
            running: if is_open { 0 } else { running.sum() },
            load,
            short_of,
            is_nested: false,
            is_faint: false,
            chevron: if is_open {
                "chevron-down"
            } else {
                "chevron-right"
            },
        };
        let pc = name.to_owned();
        let turn = cx.listener(move |shell, _, _, cx| {
            if !shell.fields.turned.remove(&pc) {
                shell.fields.turned.insert(pc.clone());
            }
            cx.notify();
        });
        self.line(line, columns, cx)
            .role(Role::Button)
            .on_click(turn)
    }

    fn line(&self, line: Line, columns: Columns, cx: &App) -> Stateful<Div> {
        let look = look(cx);
        let name = div()
            .text_size(ui::CONTROL)
            .font_weight(match line.is_nested {
                true => FontWeight::MEDIUM,
                false => FontWeight::SEMIBOLD,
            })
            .when(line.is_faint, |name| name.text_color(look.quiet))
            .child(line.name.clone());
        let warning = self.warning(&line.id, line.warnings, cx);
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(8.))
            .child(name)
            .children(line.beside)
            .children(warning);
        let icon = div()
            .flex()
            .flex_none()
            .w(px(18.))
            .justify_center()
            .child(ui::icon(line.icon).text_color(look.quiet));
        let running = (line.running > 0).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(ui::mark(State::Working, true, &look, cx))
                .child(small(line.running.to_string(), cx))
        });
        let running = div()
            .id(SharedString::from(format!("running-{}", line.id)))
            .flex_none()
            .w(columns.running)
            .children(running)
            .when(line.running > 0, |cell| {
                let words = format!("{} running", line.running);
                cell.role(Role::Label)
                    .aria_label(words.clone())
                    .tooltip(ui::tip(words, &self.holes))
            });
        let gauges = [Short::Cpu, Short::Memory, Short::Disk].map(|what| {
            let gauge = line.load.as_ref().map(|load| {
                let id = SharedString::from(format!("{what:?}-{}", line.id));
                let is_short = line.short_of.contains(&what);
                self.gauge(id, load, what, is_short, columns.is_wide, cx)
            });
            let cell = div().flex_none().w(columns.of(what));
            cell.children(gauge)
        });
        let arrow = columns
            .is_wide
            .then(|| ui::icon(line.chevron).text_color(look.faint));
        panel(cx)
            .id(line.id)
            .named(line.name)
            .relative()
            .tab_index(0)
            .flex_nowrap()
            .min_h(px(40.))
            .py(px(6.))
            .pr(px(14.))
            .gap_x(columns.gap)
            .when(line.is_nested, |row| row.pl(px(34.)))
            .cursor_pointer()
            .hover(|style| style.bg(look.raise_2))
            .ring(look.focus)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(icon)
                    .child(words),
            )
            .child(running)
            .children(gauges)
            .children(arrow)
    }

    fn warning(&self, of: &str, warnings: Warnings, cx: &App) -> Option<Stateful<Div>> {
        let look = look(cx);
        let (tone, lines) = warnings.worst_first()?;
        let sentences: Vec<_> = lines.iter().map(|it| it.trim_end_matches('.')).collect();
        let colour = match tone {
            Tone::Note => look.faint,
            Tone::Short => look.text,
            Tone::NeedsYou => look.needs_you,
            Tone::Failed => look.failed,
        };
        let warning = div()
            .id(SharedString::from(format!("warning-{of}")))
            .role(Role::Image)
            .named(sentences.join(". "))
            .flex_none()
            .tooltip(ui::tip(lines.join("\n"), &self.holes))
            .child(ui::icon("triangle-alert").text_color(colour));
        Some(warning)
    }

    fn gauge(
        &self,
        id: SharedString,
        load: &Load,
        what: Short,
        is_short: bool,
        has_number: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let look = look(cx);
        let is_old = self.hub.read(cx).as_of().is_some();
        let is_short = is_short && !is_old;
        let level = if is_short { look.text } else { look.quiet };
        let says = says(load, what);
        let share = f32::from(says.percent_used) / 100.;
        let gauge = div()
            .flex()
            .flex_none()
            .flex_col()
            .justify_end()
            .w(px(4.))
            .h(px(16.))
            .rounded(px(2.))
            .overflow_hidden()
            .bg(look.raise_3)
            .child(div().w_full().h(relative(share)).bg(level));
        let number = has_number.then(|| {
            small(says.number.clone(), cx)
                .whitespace_nowrap()
                .when(is_short, |number| {
                    number
                        .text_color(look.text)
                        .font_weight(FontWeight::SEMIBOLD)
                })
        });
        div()
            .id(id)
            .role(Role::Meter)
            .aria_label(says.whole.clone())
            .tooltip(ui::tip(says.whole, &self.holes))
            .flex()
            .items_center()
            .gap(px(7.))
            .when(is_old, |meter| meter.opacity(ui::OLD))
            .child(gauge)
            .children(number)
    }
}

fn titles(columns: Columns, as_of: Option<String>, cx: &App) -> Div {
    let title =
        |words: &'static str, width| small(words, cx).flex_none().whitespace_nowrap().w(width);
    div()
        .w_full()
        .flex()
        .pl(px(16.))
        .pr(px(14.))
        .gap_x(columns.gap)
        .child(small(as_of.unwrap_or_default(), cx).flex_1().min_w_0())
        .child(title("CPU", columns.cpu))
        .child(title("Memory", columns.memory))
        .child(title("Disk", columns.disk))
        .children(columns.is_wide.then(|| div().flex_none().w(px(16.))))
}

fn small(words: impl Into<SharedString>, cx: &App) -> Div {
    ui::quiet(words, cx).text_size(SMALL)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_warning_looks_like_the_worst_of_them_and_names_that_first() {
        assert!(Warnings::default().worst_first().is_none());
        let short_of = [Short::Disk, Short::Memory];
        let mut warnings = Warnings::default();
        warnings.add(Tone::Note, "No autostart");
        warnings.add_shortages(&short_of);
        let (tone, lines) = warnings.worst_first().unwrap();
        assert_eq!(tone, Tone::NeedsYou);
        assert_eq!(lines, ["Low disk", "Low memory", "No autostart"]);

        let mut pc = Warnings::default();
        let mut its = Warnings::default();
        its.add(Tone::Failed, "Its folder is gone");
        pc.add_shortages(&short_of);
        pc.add_all_of("Ubuntu", its);
        let (tone, lines) = pc.worst_first().unwrap();
        assert_eq!(tone, Tone::Failed);
        assert_eq!(lines[0], "Ubuntu: Its folder is gone");
    }
}
