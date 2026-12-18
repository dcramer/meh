use crate::{
    logos,
    look::{Look, look},
    names::Named as _,
    over::{Kind, Line},
    shell::{At, Shell},
    ui::{self, Ring as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    compose::{self, Fit},
    limits,
    words::{self, Room},
};
use meh_link::api::for_worker;
use meh_proto::{id::ProfileId, profile::Harness};

const GAP: f32 = 4.;
const METER: f32 = 22.;
pub const CHIP_PADDING: Pixels = px(8.);
const GETTING_READY: &str = "Getting your agents ready";

#[derive(Clone, Copy)]
enum Lead {
    None,
    Icon(&'static str),
    Agent(Harness),
}

struct Chip {
    id: &'static str,
    lead: Lead,
    words: String,
    aside: Option<String>,
    limit: limits::Chip,
    name: String,
    opens: Option<Kind>,
    open_ended: bool,
    signs_in: bool,
}

impl Chip {
    fn new(id: &'static str, lead: Lead, words: String) -> Self {
        Self {
            id,
            lead,
            name: words.clone(),
            words,
            aside: None,
            limit: limits::Chip::default(),
            opens: None,
            open_ended: false,
            signs_in: false,
        }
    }

    fn opens(self, kind: Kind) -> Self {
        Self {
            opens: Some(kind),
            open_ended: true,
            ..self
        }
    }

    fn width(&self, window: &Window) -> f32 {
        let gap = 7.;
        let mut parts = vec![];
        match self.lead {
            Lead::None => {}
            Lead::Icon(_) => parts.push(13.),
            Lead::Agent(_) => parts.push(f32::from(ui::AGENT)),
        }
        if !self.words.is_empty() {
            parts.push(text_width(&self.words, window));
        }
        if let Some(aside) = &self.aside {
            parts.push(text_width(aside, window));
        }
        if self.limit.meter.is_some() {
            parts.push(METER);
        }
        if let Some(words) = &self.limit.words {
            parts.push(text_width(words, window));
        }
        if self.open_ended {
            parts.push(12.);
        }
        let edges = 18.;
        parts.iter().sum::<f32>() + gap * parts.len().saturating_sub(1) as f32 + edges
    }
}

fn text_width(words: &str, window: &Window) -> f32 {
    let run = TextRun {
        len: words.len(),
        font: font(crate::look::SANS),
        color: black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(
        SharedString::from(words.to_owned()),
        px(13.),
        &[run],
        None,
    );
    f32::from(line.width).ceil()
}

impl Shell {
    pub fn room_left(&self, cx: &App) -> Option<(String, Room)> {
        let index = &self.hub.read(cx).index;
        let id = self.profile(cx)?;
        let profile = index.state.profiles.get(&id)?;
        let readings = index.quotas.get(&id).map_or(&[][..], |readings| readings);
        let room = Room::of(profile, readings, meh_client::now_ms());
        Some((profile.name.clone(), room))
    }

    fn chips_at(&self, fit: Fit, cx: &App) -> Vec<Chip> {
        let hub = self.hub.read(cx);
        let started = matches!(self.at, At::Thread(_));
        let shorter = |than: Fit| fit as u8 >= than as u8;
        let profile = self
            .profile(cx)
            .and_then(|id| Some((id, hub.index.state.profiles.get(&id)?)));
        let limit = self
            .room_left(cx)
            .map_or_else(limits::Chip::default, |(_, room)| {
                limits::chip(&room, meh_client::now_ms())
            });
        let choice = self.choice(cx).zip(self.profile(cx));
        let said = |say: fn(&_, &_) -> String| {
            choice
                .as_ref()
                .map(|(choice, profile)| say(choice, self.models_of(*profile)))
        };
        let model = said(words::choice);
        let project = match self.at {
            At::New(None) => {
                let ask = Chip::new("project", Lead::Icon("folder"), "Choose a project".into());
                return vec![ask.opens(Kind::Projects)];
            }
            At::New(Some(project)) if hub.index.state.is_for_chats(project) => {
                Some(("message-circle", "No project".to_owned()))
            }
            At::New(Some(project)) => {
                Some(("folder", meh_client::project_name(&hub.index, project)))
            }
            _ => None,
        };

        if fit == Fit::One {
            let lead = profile.map_or(Lead::None, |(_, profile)| Lead::Agent(profile.harness));
            let short = said(words::model_only);
            let words = short.unwrap_or_else(|| {
                if self.is_getting_agents_ready(cx) {
                    GETTING_READY.into()
                } else {
                    "Sign in to an agent".into()
                }
            });
            let project = project.map(|(_, name)| name);
            let words = [project.clone(), Some(words)];
            let words = words.into_iter().flatten().collect::<Vec<_>>().join(", ");
            let mut chip = Chip::new("choices", lead, words).opens(Kind::Choices);
            let known = [
                project,
                profile.map(|(_, profile)| profile.name.clone()),
                limit.words.clone(),
                model,
            ];
            chip.name = known.into_iter().flatten().collect::<Vec<_>>().join(", ");
            chip.limit = limits::Chip {
                words: None,
                ..limit
            };
            return vec![chip];
        }

        let mut chips = vec![];
        if let Some((icon, name)) = project {
            chips.push(Chip::new("project", Lead::Icon(icon), name).opens(Kind::Projects));
        }
        let place = match (self.at, &self.composer.start.on) {
            (At::New(_), Some(on)) => Some(compose::where_name(&hub.index, on)),
            (At::New(_), None) => Some("Choose a device".to_owned()),
            _ => None,
        };
        if let Some(name) = place {
            let icon = match &self.composer.start.on {
                Some(on) => logos::place(hub, on),
                None => "monitor",
            };
            let mut chip = Chip::new("where", Lead::Icon(icon), name);
            if self.composer.start.on.is_some() {
                chip.name = format!("Runs on {}", chip.words);
            }
            if shorter(Fit::IconForPlace) {
                chip.words.clear();
            }
            chips.push(chip.opens(Kind::Computers));
        }
        match profile {
            Some(_) if started && !limit.is_known => {}
            Some((_, profile)) => {
                let lead = Lead::Agent(profile.harness);
                let mut chip = Chip::new("profile", lead, profile.name.clone());
                chip.limit = limit;
                if let Some(words) = &chip.limit.words {
                    chip.name = format!("{}, {words}", chip.words);
                }
                if shorter(Fit::LogoForProfile) {
                    chip.words.clear();
                    chip.limit.words = None;
                }
                chip.opens = Some(Kind::Profiles);
                chip.open_ended = !started;
                chips.push(chip);
            }
            None if started => {}
            None if self.is_getting_agents_ready(cx) => {
                chips.push(Chip::new("profile", Lead::None, GETTING_READY.into()));
            }
            None => {
                let words = "Sign in to an agent".to_owned();
                let mut chip = Chip::new("profile", Lead::None, words).opens(Kind::Profiles);
                chip.signs_in = hub.index.state.profiles.is_empty();
                chip.open_ended &= !chip.signs_in;
                chips.push(chip);
            }
        }
        if let Some(full) = model {
            let words = said(words::model_only).unwrap_or_default();
            let mut chip = Chip::new("model", Lead::None, words).opens(Kind::Models);
            let effort = choice.and_then(|(choice, _)| choice.effort);
            chip.aside = effort
                .filter(|_| !shorter(Fit::ModelAlone))
                .map(|effort| words::effort_name(&effort));
            chip.name = full;
            chips.push(chip);
        }
        chips
    }

    pub fn render_chips(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let width = |fit| {
            let chips = self.chips_at(fit, cx);
            let gaps = GAP * chips.len().saturating_sub(1) as f32;
            chips.iter().map(|chip| chip.width(window)).sum::<f32>() + gaps
        };
        let room = f32::from(self.chips.get().size.width);
        let fit = if room > 0. {
            Fit::into(room, width)
        } else {
            Fit::Full
        };
        let chips = self.chips_at(fit, cx);
        let gone: Vec<_> = ["project", "where", "profile", "model", "choices"]
            .into_iter()
            .filter(|id| chips.iter().all(|chip| chip.id != *id))
            .collect();
        self.spots.forget(&gone);
        chips
            .into_iter()
            .enumerate()
            .map(|(at, chip)| {
                let has_ground = chip.open_ended || chip.signs_in;
                let hangs = at == 0 && !has_ground;
                self.render_chip(chip, cx)
                    .when(hangs, |chip| chip.ml(-CHIP_PADDING))
                    .into_any_element()
            })
            .collect()
    }

    fn render_chip(&self, chip: Chip, cx: &mut Context<Self>) -> Stateful<Div> {
        let look = look(cx);
        let lead = match chip.lead {
            Lead::None => None,
            Lead::Icon(name) => Some(
                ui::icon(name)
                    .size(px(13.))
                    .text_color(look.quiet)
                    .into_any_element(),
            ),
            Lead::Agent(harness) => Some(ui::agent(harness, &look).into_any_element()),
        };
        let shortened = chip.name != chip.words;
        let tip = ui::tip(chip.name.clone(), &self.holes);
        let (open_ended, signs_in) = (chip.open_ended, chip.signs_in);
        let row = div()
            .id(chip.id)
            .relative()
            .flex()
            .min_w_0()
            .items_center()
            .gap(px(7.))
            .h(px(28.))
            .px(CHIP_PADDING)
            .rounded(px(6.))
            .text_size(px(13.))
            .ring(look.focus)
            .when(open_ended, |row| row.bg(look.raise_2))
            .when(!open_ended && !signs_in, |row| row.text_color(look.quiet))
            .when(signs_in, |row| {
                row.bg(look.text)
                    .text_color(look.ink)
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .children(lead)
            .when(!chip.words.is_empty(), |row| {
                row.child(div().min_w_0().truncate().child(chip.words))
            })
            .children(
                chip.aside
                    .map(|aside| div().flex_none().text_color(look.quiet).child(aside)),
            )
            .children(
                chip.limit
                    .meter
                    .map(|left| meter(left, METER, chip.limit.old, &look)),
            )
            .children(chip.limit.words.map(|words| {
                div()
                    .flex_none()
                    .text_color(if chip.limit.old {
                        look.faint
                    } else {
                        look.quiet
                    })
                    .child(words)
            }))
            .when(open_ended, |row| {
                row.child(
                    ui::icon("chevron-down")
                        .size(px(12.))
                        .text_color(look.quiet),
                )
            })
            .child(self.spots.record(chip.id.into()))
            .when(shortened, |row| row.tooltip(tip));
        match chip.opens {
            None => row,
            Some(kind) => row
                .role(Role::Button)
                .named(chip.name)
                .tab_index(0)
                .cursor_pointer()
                .when(!signs_in, |row| row.hover(|style| style.bg(look.raise_3)))
                .when(signs_in, |row| row.hover(|style| style.opacity(0.88)))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    if signs_in {
                        shell.add_profile(window, cx)
                    } else {
                        shell.open_picker(kind.clone(), window, cx)
                    }
                })),
        }
    }

    pub fn open_picker(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(kind, Kind::Profiles) {
            self.ask_past(window, cx);
        }
        if matches!(kind, Kind::Models) {
            self.ask_for_new_models(window, cx);
        }
        self.show_list(kind, window, cx);
    }

    pub fn choice_lines(&self, cx: &App) -> Vec<Line> {
        let chips = self.chips_at(Fit::Full, cx);
        chips
            .into_iter()
            .map(|chip| {
                let about = match chip.id {
                    "project" => "Project",
                    "where" => "Runs on",
                    "profile" => "Profile",
                    _ => "Model",
                };
                let (icon, harness) = match chip.lead {
                    Lead::Icon(name) => (Some(name), None),
                    Lead::Agent(harness) => (None, Some(harness)),
                    Lead::None => (Some("cpu"), None),
                };
                let words = [Some(chip.words), chip.aside, chip.limit.words];
                let line = Line {
                    icon,
                    harness,
                    title: about.into(),
                    right: words.into_iter().flatten().collect::<Vec<_>>().join(", "),
                    ..Line::default()
                };
                match chip.opens {
                    None => Line {
                        then: Some(crate::over::then(|_, _, _| {})),
                        off: true,
                        ..line
                    },
                    Some(kind) => Line {
                        then: Some(crate::over::then(move |shell, window, cx| {
                            shell.open_picker(kind.clone(), window, cx)
                        })),
                        ..line
                    },
                }
            })
            .collect()
    }

    fn ask_past(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const LONGEST: u64 = 31;
        let Some(link) = self.link(cx) else { return };
        let since_ms = meh_client::now_ms().saturating_sub(LONGEST * words::DAY_MS);
        let workers = self.hub.read(cx).index.workers.iter();
        let online: Vec<_> = workers
            .filter(|(_, info)| info.online)
            .map(|(id, _)| *id)
            .collect();
        self.past.clear();
        for worker in online {
            let asked = link.ask_worker(worker, for_worker::Usage { since_ms });
            self.ask_either(asked, window, cx, |shell, report, _, cx| {
                shell.past.extend(report.ok());
                cx.notify();
            });
        }
    }

    pub fn render_limits(&self, alone: bool, cx: &App) -> Option<AnyElement> {
        let look = look(cx);
        let id: ProfileId = self.profile(cx)?;
        let index = &self.hub.read(cx).index;
        let profile = index.state.profiles.get(&id)?;
        if let (At::New(Some(project)), Some(on)) = (self.at, &self.composer.start.on)
            && !compose::is_signed_in_at(index, project, id, on)
        {
            return None;
        }
        let now = meh_client::now_ms();
        let limits = limits::limits(index, id, &self.past, now);
        let spent = limits::spent(&self.past, id, now);
        let rows = limits.windows.into_iter().map(|window| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .text_size(px(12.))
                .child(div().flex_none().w(px(86.)).truncate().child(window.name))
                .child(meter(window.left.unwrap_or(0.), 64., window.old, &look))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(if window.old { look.faint } else { look.quiet })
                        .child(window.words),
                )
        });
        let small = |words: String| {
            div()
                .text_size(px(12.))
                .line_height(relative(1.45))
                .text_color(look.faint)
                .child(words)
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(7.))
                .px(px(9.))
                .pt(px(8.))
                .pb(px(9.))
                .child(match alone {
                    true => div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(ui::agent(profile.harness, &look))
                        .child(
                            div()
                                .flex_none()
                                .font_weight(FontWeight::MEDIUM)
                                .child(profile.name.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.))
                                .text_color(look.quiet)
                                .child(words::account(profile.harness, &profile.account)),
                        ),
                    false => div()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(look.quiet)
                        .child(format!("{}'s limits", profile.name)),
                })
                .children(rows)
                .children(limits.pace.map(|pace| {
                    div()
                        .text_size(px(12.))
                        .line_height(relative(1.45))
                        .child(pace)
                }))
                .children(spent.map(|spent| {
                    div()
                        .text_size(px(12.))
                        .text_color(look.quiet)
                        .child(format!("{spent}."))
                }))
                .child(small(limits.about))
                .into_any_element(),
        )
    }
}

pub fn meter(left: f64, width: f32, old: bool, look: &Look) -> Div {
    let share = (left / 100.).clamp(0., 1.) as f32;
    div()
        .flex_none()
        .w(px(width))
        .h(px(4.))
        .rounded_full()
        .bg(look.raise_3)
        .child(div().h_full().w(relative(share)).rounded_full().bg(if old {
            look.faint
        } else {
            look.quiet
        }))
}
