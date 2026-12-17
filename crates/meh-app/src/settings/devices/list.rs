use super::{joined, load::says, offline};
use crate::{
    logos,
    look::look,
    names::Named as _,
    rows::{group, needs_you, panel},
    shell::{At, Shell},
    ui::{self, Ring as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    devices::{self, Home, Shows},
    limits::capital,
    words,
};
use meh_link::{
    load::{Load, Short},
    pairing::DeviceKind,
};
use meh_proto::{id::DeviceId, thread::Mark};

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

struct Line {
    id: SharedString,
    name: String,
    lead: AnyElement,
    beside: Vec<AnyElement>,
    words: Option<String>,
    running: usize,
    load: Option<Load>,
    is_nested: bool,
    is_faint: bool,
    chevron: &'static str,
}

impl Shell {
    pub(super) fn device_list(&self, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let hub = self.hub.read(cx);
        let gateway = self.gateway(cx);
        let mut all: Vec<_> = hub.index.state.devices.iter().collect();
        all.retain(|(id, device)| {
            Some(**id) == gateway
                || device.kind == DeviceKind::Computer
                || hub.index.workers.contains_key(id)
        });
        all.sort_by_key(|(id, device)| (Some(**id) != gateway, device.name.to_lowercase()));
        let all: Vec<_> = all.into_iter().map(|(id, _)| *id).collect();
        let columns = Columns::in_a(width);
        let mut rows = vec![];
        for home in devices::by_pc(&hub.index, &all) {
            match home {
                Home::Device(id) => rows.extend(self.device_row(id, None, columns, cx)),
                Home::Pc { name, systems } => {
                    let is_open = (systems.len() <= FEW) != self.fields.turned.contains(&name);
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
            .child(titles(columns, cx))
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
        let info = hub.index.workers.get(&id).cloned().unwrap_or_default();
        let load = hub.index.loads.get(&id).filter(|_| pc.is_none()).cloned();
        let update = self.update_of(id, cx);
        let needs_github = self.needs_github(id, cx);
        let problem = info.problems.first().filter(|_| info.online);

        let is_shut_in = self.gateway(cx) == Some(id) && devices::is_shut_in(&hub.index, id);
        let has_no_autostart = info.online && info.to_stay_on.is_some();
        let trouble = load.as_ref().and_then(Load::trouble);
        let has_low_disk = has_low_disk(load.as_ref());
        let wrong = problem
            .map(|problem| capital(problem))
            .or_else(|| update.went_wrong.then(|| update.words.clone()))
            .or_else(|| trouble.clone().filter(|_| has_low_disk))
            .or_else(|| needs_github.then(|| "GitHub signed out".to_owned()))
            .or(trouble)
            .or_else(|| is_shut_in.then(|| "Only reachable from this PC".to_owned()))
            .or_else(|| has_no_autostart.then(|| "No autostart".to_owned()));

        let mut about = vec![];
        if self.gateway(cx) == Some(id) {
            about.push("Gateway".to_owned());
        }
        if !info.online {
            about.push(offline(&info, meh_client::now_ms()));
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
                .ml(px(-6.))
                .on_mouse_down(MouseButton::Left, keep)
                .child(self.sign_icon(id, sign, cx))
        });
        let beside = (!about.is_empty()).then(|| small(about, cx).into_any_element());
        let beside = beside
            .into_iter()
            .chain(group.map(IntoElement::into_any_element))
            .chain(sign.map(IntoElement::into_any_element));

        let lead = if problem.is_some() || update.went_wrong {
            let mark = ui::icon("x").text_color(look(cx).failed);
            mark.into_any_element()
        } else if needs_github || has_low_disk {
            needs_you(cx).into_any_element()
        } else {
            let mark = ui::icon(logos::device(hub, id)).text_color(look(cx).quiet);
            mark.into_any_element()
        };
        let line = Line {
            id: format!("device-{id}").into(),
            name: pc.map_or_else(
                || device.name.clone(),
                |pc| devices::without_its_pc(&device.name, pc),
            ),
            lead,
            beside: beside.collect(),
            words: wrong,
            running: if info.online {
                self.running_on(id, cx)
            } else {
                0
            },
            load,
            is_nested: pc.is_some(),
            is_faint: !info.online,
            chevron: "chevron-right",
        };
        let open = cx.listener(move |shell, _, window, cx| shell.go(At::Device(id), window, cx));
        Some(self.line(line, columns, cx).role(Role::Link).on_click(open))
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
        let online = |id: &&DeviceId| hub.index.workers.get(id).is_some_and(|it| it.online);
        let online = systems.iter().filter(online).count();
        let needs_you_count = systems.iter().filter(|id| self.needs_you(**id, cx)).count();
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
        let needs_you_words = match needs_you_count {
            _ if is_open => None,
            0 => None,
            1 => Some("1 needs you".to_owned()),
            n => Some(format!("{n} need you")),
        };
        let trouble = load.as_ref().and_then(Load::trouble);
        let has_low_disk = has_low_disk(load.as_ref());
        let wrong = trouble.clone().filter(|_| has_low_disk);
        let wrong = wrong.or(needs_you_words).or(trouble);
        let lead = match has_low_disk || (needs_you_count > 0 && !is_open) {
            true => needs_you(cx).into_any_element(),
            false => ui::icon("system-windows")
                .text_color(look(cx).quiet)
                .into_any_element(),
        };
        let running = systems.iter().map(|id| self.running_on(*id, cx));
        let line = Line {
            id: format!("pc-{name}").into(),
            name: name.to_owned(),
            lead,
            beside: vec![small(about.join(", "), cx).into_any_element()],
            words: wrong,
            running: if is_open { 0 } else { running.sum() },
            load,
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
            .text_size(px(13.))
            .font_weight(match line.is_nested {
                true => FontWeight::MEDIUM,
                false => FontWeight::SEMIBOLD,
            })
            .when(line.is_faint, |name| name.text_color(look.quiet))
            .child(line.name.clone());
        let first = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(8.))
            .child(name)
            .children(line.beside);
        let words = line.words.map(|words| small(words, cx).truncate());
        let (beneath, below) = match columns.is_wide {
            true => (words, None),
            false => (None, words.map(|words| words.w_full().pl(px(30.)))),
        };
        let words = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(first)
            .children(beneath);
        let lead = div()
            .flex()
            .flex_none()
            .w(px(18.))
            .justify_center()
            .child(line.lead);
        let running = (line.running > 0).then(|| {
            let mark = SharedString::from(format!("busy-{}", line.id));
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .child(ui::mark(Mark::Running, mark, &look))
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
                self.gauge(id, load, what, columns.is_wide, cx)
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
            .content_center()
            .gap_y(px(2.))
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
                    .child(lead)
                    .child(words),
            )
            .child(running)
            .children(gauges)
            .children(arrow)
            .children(below)
    }

    fn gauge(
        &self,
        id: SharedString,
        load: &Load,
        what: Short,
        has_number: bool,
        cx: &App,
    ) -> Stateful<Div> {
        let look = look(cx);
        let is_short = load.is_short_of(what);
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
            .child(gauge)
            .children(number)
    }
}

fn titles(columns: Columns, cx: &App) -> Div {
    let title =
        |words: &'static str, width| small(words, cx).flex_none().whitespace_nowrap().w(width);
    div()
        .w_full()
        .flex()
        .pl(px(16.))
        .pr(px(14.))
        .gap_x(columns.gap)
        .child(div().flex_1())
        .child(title("Running", columns.running))
        .child(title("CPU", columns.cpu))
        .child(title("Memory", columns.memory))
        .child(title("Disk", columns.disk))
        .children(columns.is_wide.then(|| div().flex_none().w(px(16.))))
}

fn small(words: impl Into<SharedString>, cx: &App) -> Div {
    ui::quiet(words, cx).text_size(SMALL)
}

fn has_low_disk(load: Option<&Load>) -> bool {
    load.is_some_and(|load| load.is_short_of(Short::Disk))
}
