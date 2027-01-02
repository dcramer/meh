use crate::{
    chips::NO_AGENTS,
    logos,
    overlays::{
        Line, Sits, below,
        devices::{DeviceLoad, DeviceRow, DeviceStatus, join_about},
        then,
    },
    shell::{At, Shell},
    theme::look,
    ui::{self, Hangs as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::tabs::Pane;
use meh_client::{
    compose::{self, Place, ProjectChoice},
    devices, formatting, harness, limits, load,
    models::{Effort, Menu, NOT_LISTED_YET, Offer},
    project_icon::{self, ProjectIcon},
    provider_keys::no_model_is_on,
    sidebar::Page,
    sign_ins::{self, key_refused},
};
use meh_link::{
    api::{agents, devices::DeviceIs, profiles::Room, threads::ChooseModel},
    placement::needs_a_model,
    shared::Where,
    system_load::ResourcePressure,
};
use meh_proto::{
    event::ModelChoice,
    extension::{ExtensionId, PageId},
    id::ProjectId,
};

impl Shell {
    fn projects_of_a_page(
        &self,
        chosen: ProjectId,
        id: ExtensionId,
        page: Option<PageId>,
        cx: &App,
    ) -> Vec<Line> {
        let index = &self.hub.read(cx).index;
        let icons = project_icon::all(&index.state.projects);
        let projects = compose::projects(index).into_iter();
        let line = |project: ProjectChoice| {
            let tile = icons.get(&project.id).cloned();
            Line {
                icon: tile.is_none().then_some(meh_client::icons::PROJECT),
                project_icon: tile,
                on: project.id == chosen,
                ..Line::new(project.name, move |shell, window, cx| {
                    shell.go(At::Extension(project.id, id, page), window, cx);
                })
            }
        };
        projects.map(line).collect()
    }

    pub fn project_lines(&self, cx: &App) -> Vec<Line> {
        if let At::Extension(project, id, page) = self.at {
            return self.projects_of_a_page(project, id, page, cx);
        }
        let At::New(chosen) = self.at else {
            return vec![];
        };
        let index = &self.hub.read(cx).index;
        let icons = project_icon::all(&index.state.projects);
        let is_chat = chosen.is_some_and(|target| target.is_chat());
        let chat = index.state.chats.keys().next().map(|id| {
            let id = *id;
            Line {
                project_icon: Some(ProjectIcon::Chat),
                on: is_chat,
                ..Line::new(compose::starts_in(index, id), |shell, window, cx| {
                    shell.new_chat(window, cx)
                })
            }
        });
        let lines = compose::projects(index)
            .into_iter()
            .map(|project| {
                let id = project.id;
                let tile = icons.get(&id).cloned();
                Line {
                    icon: tile.is_none().then_some(meh_client::icons::PROJECT),
                    project_icon: tile,
                    on: chosen.is_some_and(|its| its.is_in(id)),
                    ..Line::new(project.name, move |shell, window, cx| {
                        shell.change_project(id.into(), window, cx)
                    })
                }
            })
            .collect::<Vec<_>>();
        let lines = chat.into_iter().chain(lines).collect();
        let new = Line {
            icon: Some("plus"),
            ..Line::new("New project…", |shell, window, cx| {
                shell.new_project(window, cx)
            })
        };
        let add = Line {
            icon: Some("folder-plus"),
            ..Line::new("Add a project…", |shell, window, cx| {
                shell.add_project(window, cx)
            })
        };
        below(lines, [new, add])
    }

    pub fn computer_lines(&self, cx: &App) -> Vec<Line> {
        let At::New(Some(project)) = self.at else {
            return vec![];
        };
        let hub = self.hub.read(cx);
        let last = hub.prefs.last_place_of(project);
        let line = |place: Place| {
            let on = place.on.clone();
            let base = Line {
                icon: Some(logos::place(hub, &on)),
                title: place.name,
                on: self.composer.start().on.as_ref() == Some(&on),
                ..Line::default()
            };
            match place.refused {
                Some(why) => base.refused(why),
                None => Line {
                    detail: place.about,
                    then: Some(then(move |shell, window, cx| {
                        shell.start_with(|start| start.pick_place(on.clone()), window, cx);
                    })),
                    ..base
                },
            }
        };
        let [anywhere, tags, computers] = compose::places(&hub.index, project, last);
        let mut lines = vec![Line::heading("Runs on")];
        lines.extend(computers.into_iter().map(line));
        if !anywhere.is_empty() || !tags.is_empty() {
            let mut any = vec![Line::default()];
            any.extend(anywhere.into_iter().map(line));
            if !tags.is_empty() {
                any.push(Line {
                    icon: Some("tag"),
                    ..Line::opens("With a tag", tags.into_iter().map(line).collect())
                });
            }
            let any = any.into_iter();
            lines.extend(any.map(|line| line.sits(Sits::BelowUntilYouSearch)));
        }
        if !hub.is_trusted_admin() {
            return lines;
        }
        let add = Line {
            icon: Some("plus"),
            ..Line::new("Add a device…", |shell, window, cx| {
                shell.add_computer(window, cx)
            })
        };
        below(lines, [add])
    }

    pub fn device_lines(&self, cx: &App) -> Vec<Line> {
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let gateway = self.gateway(cx);
        let is_old = hub.as_of().is_some();
        let now = meh_client::now_ms();
        let mut lines = Vec::new();
        for id in self.listed_devices(cx) {
            let its = index.device(id);
            let name = compose::name(index, id);
            let load = its.is_online().then(|| index.loads.get(&id)).flatten();
            let status = match its.is {
                DeviceIs::Online => DeviceStatus::Online,
                DeviceIs::Restarting => DeviceStatus::Updating,
                DeviceIs::Offline | DeviceIs::Suspended | DeviceIs::Unknown => {
                    DeviceStatus::Offline
                }
            };
            let warning = self.device_warning(id, cx);
            let mut about = vec![name.clone()];
            if Some(id) == gateway {
                about.push("Gateway".to_owned());
            }
            if let Some((_, reasons)) = &warning {
                about.extend(reasons.iter().cloned());
            }
            let device_load = match (status, load) {
                (DeviceStatus::Offline, _) => {
                    about.push(devices::since_when(&its, now));
                    None
                }
                (DeviceStatus::Updating, _) => {
                    about.push("Updating".to_owned());
                    None
                }
                (DeviceStatus::Online, Some(load)) => {
                    about.push(load::agents_running(index, id, load));
                    about.push(format!("{}% CPU", load.cpu_percent));
                    Some(DeviceLoad {
                        running: load::running_agents(index, id),
                        most_turns: load.most_turns,
                        cpu_percent: load.cpu_percent,
                        cpu_short: its.is_short_of(ResourcePressure::Cpu),
                    })
                }
                (DeviceStatus::Online, None) => None,
            };
            lines.push(Line {
                icon: Some(logos::device(hub, id)),
                about: join_about(about),
                device: Some(DeviceRow {
                    load: device_load,
                    status,
                    warning: warning.map(|(tone, _)| tone),
                    is_old,
                }),
                ..Line::new(name, move |shell, window, cx| {
                    shell.go(At::Device(id), window, cx);
                })
            });
        }
        let manage = Line {
            icon: Some("list"),
            ..Line::new("All devices", |shell, window, cx| {
                shell.go(At::Settings(Page::Devices), window, cx)
            })
        };
        let mut footer = vec![manage];
        if hub.is_trusted_admin() {
            footer.push(Line {
                icon: Some("plus"),
                ..Line::new("Add a device", |shell, window, cx| {
                    shell.add_computer(window, cx)
                })
            });
        }
        below(lines, footer)
    }

    pub fn profile_lines(&self, pane: Pane, cx: &App) -> Vec<Line> {
        let hub = self.hub.read(cx);
        let space = self
            .at_in(pane)
            .thread()
            .and_then(|it| hub.board.space_start(it));
        let target = match self.at_in(pane) {
            At::New(Some(target)) => Some(target),
            _ if space.is_some() => None,
            _ => return vec![],
        };
        if hub.index.state.agents_on().next().is_none() {
            let add = Line {
                icon: Some(meh_client::icons::EXTENSIONS),
                ..Line::new("Add one…", |shell, window, cx| {
                    shell.go(At::Settings(Page::Extensions), window, cx);
                })
            };
            return below(vec![Line::note(NO_AGENTS)], vec![add]);
        }
        let now = meh_client::now_ms();
        let start = match &space {
            Some((_, start)) => start,
            None => self.composer_in(pane).start(),
        };
        let on = start.on.as_ref();
        let place = match on {
            Some(Where::Computer { id }) => hub.device_name(*id),
            Some(on @ Where::Tag { .. }) => {
                format!("any {} device", compose::where_name(&hub.index, on))
            }
            _ => "any device".to_owned(),
        };
        let (candidates, hidden) = match (&space, target) {
            (Some((space, _)), _) => compose::space::candidates(&hub.index, *space, now),
            (None, Some(target)) => compose::candidates(&hub.index, target, on, now),
            (None, None) => (vec![], 0),
        };
        let now_on = start.profile;
        let mut lines = vec![];
        for candidate in candidates {
            let (id, harness) = (candidate.profile, candidate.harness);
            let on = now_on == Some(id);
            let line = Line {
                harness: Some(harness),
                also: candidate.account,
                on,
                ..Line::default()
            };
            lines.push(if !candidate.signed_in {
                Line {
                    about: key_refused(&hub.index, id)
                        .unwrap_or_else(|| format!("Not signed in on {place}")),
                    button: Some(sign_ins::button(&hub.index.state.profiles[&id].account)),
                    title: candidate.name,
                    then: Some(then(move |shell, window, cx| {
                        shell.sign_in_to(id, window, cx)
                    })),
                    ..line
                }
            } else {
                let about = match &candidate.room {
                    Room::Left { .. } => formatting::room(&candidate.room, now),
                    Room::Out { .. } | Room::PerUse | Room::Unknown => String::new(),
                };
                Line {
                    title: candidate.name,
                    right: limits::in_short(&candidate.room, now),
                    about,
                    off: candidate.room.is_out(),
                    then: Some(then(move |shell, window, cx| {
                        shell.pick_profile(id, window, cx);
                    })),
                    ..line
                }
            });
        }
        let mut last = vec![Line {
            icon: Some("plus"),
            ..Line::new("Add a profile…", |shell, window, cx| {
                shell.add_profile(window, cx)
            })
        }];
        if hidden > 0 {
            let words = formatting::count(hidden as u64, "more profile");
            let are = if hidden == 1 { "is" } else { "are" };
            last.push(Line::default());
            last.push(Line {
                note: true,
                ..Line::new(
                    format!("{words} {are} in other groups."),
                    move |shell, window, cx| match target.and_then(|its| its.project()) {
                        Some(project) => shell.go(At::Project(project), window, cx),
                        None => shell.go(At::Settings(Page::Profiles), window, cx),
                    },
                )
            });
        }
        below(lines, last)
    }

    pub fn model_lines(&self, pane: Pane, cx: &App) -> Vec<Line> {
        let (Some(profile), Some(choice)) = (self.profile(pane, cx), self.choice(pane, cx)) else {
            return vec![];
        };
        let index = &self.hub.read(cx).index;
        let offered = match self.at_in(pane) {
            At::Thread(thread) => index.threads.get(&thread).map_or(vec![], |listed| {
                agents::offered_on(index, listed.worker, profile)
            }),
            At::New(Some(project)) => self.composer_in(pane).start().offered(index, project),
            _ => vec![],
        };
        let now = meh_client::now_ms();
        let menu = Menu::of(index, offered, profile, &choice, now);
        if let Some(key) = needs_a_model(index, profile) {
            let turn_on = Line {
                icon: Some("list-checks"),
                ..Line::new("Turn one on…", move |shell, window, cx| {
                    shell.go(At::KeyModels(key), window, cx);
                })
            };
            return below(
                vec![Line::note(no_model_is_on(&index.state, profile))],
                vec![turn_on],
            );
        }
        if menu.is_empty() {
            return vec![Line::note(NOT_LISTED_YET)];
        }
        let line = |offer: Offer| Line {
            about: offer.model.description.replace(" · ", ". "),
            right: offer.aside(now),
            off: offer.room.is_out(),
            on: offer.is_chosen,
            ..Line::new(offer.model.name.clone(), move |shell, window, cx| {
                shell.switch_model(pane, &offer, window, cx)
            })
        };
        let front = menu.front.into_iter().enumerate();
        let numbered = front.map(|(at, offer)| Line {
            key: ('1'..='9').nth(at),
            ..line(offer)
        });
        let mut lines: Vec<_> = numbered.collect();
        if !menu.efforts.is_empty() {
            lines.push(Line::default());
            lines.push(effort_line(pane, menu.efforts));
        }
        if !menu.more.is_empty() {
            let more = menu.more.into_iter().map(line).collect();
            lines.push(Line::default());
            lines.push(Line::opens("More models", more));
        }
        lines
    }

    pub fn render_model_notes(&self, pane: Pane, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let profile = hub.index.state.profiles.get(&self.profile(pane, cx)?)?;
        let elsewhere = harness::limits_seen_elsewhere(&profile.account);
        let running = matches!(self.at_in(pane), At::Thread(thread)
            if hub.index.threads.get(&thread).is_some_and(|l| l.status.is_in_a_turn()));
        if elsewhere.is_none() && !running {
            return None;
        }
        let notes = div()
            .mt(px(5.))
            .border_t_1()
            .border_color(look(cx).line)
            .px(px(9.))
            .pt(px(7.))
            .pb(px(4.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_size(ui::text::NOTE)
            .text_color(look(cx).faint)
            .when_some(elsewhere, |notes, elsewhere| {
                let manage = ui::button("manage-usage", "Manage usage", ui::Weight::Quiet, cx);
                let manage = manage.on_click(|_, _, cx| cx.open_url(elsewhere.page));
                notes.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(format!("Using {} plan", elsewhere.on))
                        .child(manage.hangs_right().text_size(ui::text::NOTE)),
                )
            })
            .when(running, |notes| {
                notes.child("Changes apply from the next turn.")
            });
        Some(notes.into_any_element())
    }

    fn switch_model(
        &mut self,
        pane: Pane,
        to: &Offer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(words) = to.effort_changed() {
            self.cant(words, cx);
        }
        self.choose_model(pane, to.choice.clone(), window, cx);
    }

    fn choose_model(
        &mut self,
        pane: Pane,
        choice: ModelChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(space) = self.space_to_start(pane, cx) {
            return self.change_space_start(space, |start| start.pick_model(choice), cx);
        }
        match self.at_in(pane) {
            At::Thread(thread) => {
                if self.choice(pane, cx).as_ref() != Some(&choice) {
                    self.tell(
                        ChooseModel {
                            thread,
                            choice,
                            was: None,
                        },
                        cx,
                    );
                }
            }
            At::New(_) => self.start_with(|start| start.pick_model(choice), window, cx),
            _ => {}
        }
        cx.notify();
    }
}

fn effort_line(pane: Pane, efforts: Vec<Effort>) -> Line {
    let level = |effort: Effort| Line {
        on: effort.is_chosen,
        right: if effort.is_usual { "Default" } else { "" }.into(),
        ..Line::new(effort.name, move |shell, window, cx| {
            shell.choose_model(pane, effort.choice.clone(), window, cx)
        })
    };
    let words = "Higher effort is more thorough, but slower and uses more tokens.";
    let levels = [Line::note(words)].into_iter();
    Line {
        on: false,
        ..Line::opens(
            "Effort",
            levels.chain(efforts.into_iter().map(level)).collect(),
        )
    }
}
