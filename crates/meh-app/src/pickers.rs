use crate::{
    chips::NO_AGENTS,
    logos,
    look::look,
    over::{Line, Sits, below, then},
    shell::{At, Shell},
    ui::{self, Hangs as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    compose::{self, Place, ProjectChoice},
    extensions, harness, limits,
    models::{Effort, Menu, NOT_LISTED_YET, Offer},
    provider_keys::no_model_is_on,
    sidebar::Page,
    sign_ins::{self, key_refused},
    usage, words,
};
use meh_link::{
    api::{agents, profiles::Room, threads::ChooseModel},
    place::needs_a_model,
    shared::Where,
};
use meh_proto::{event::ModelChoice, id::ProjectId};

impl Shell {
    fn projects_of_a_page(&self, chosen: ProjectId, id: extensions::Id, cx: &App) -> Vec<Line> {
        let projects = compose::projects(&self.hub.read(cx).index).into_iter();
        let line = |project: ProjectChoice| Line {
            icon: Some("folder"),
            on: project.id == chosen,
            ..Line::new(project.name, move |shell, window, cx| {
                shell.go(At::Extension(project.id, id), window, cx);
            })
        };
        projects.map(line).collect()
    }

    pub fn project_lines(&self, cx: &App) -> Vec<Line> {
        if let At::Extension(project, id) = self.at {
            return self.projects_of_a_page(project, id, cx);
        }
        let At::New(chosen) = self.at else {
            return vec![];
        };
        let index = &self.hub.read(cx).index;
        let is_chat = chosen.is_some_and(|project| index.state.is_for_chats(project));
        let chat = index.state.chats().next().map(|id| Line {
            icon: Some(meh_client::project_icon(index, id)),
            on: is_chat,
            ..Line::new(compose::starts_in(index, id), |shell, window, cx| {
                shell.new_chat(window, cx)
            })
        });
        let lines = compose::projects(index)
            .into_iter()
            .map(|project| {
                let id = project.id;
                Line {
                    icon: Some("folder"),
                    on: Some(id) == chosen,
                    ..Line::new(project.name, move |shell, window, cx| {
                        shell.change_project(id, window, cx)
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
        let last = hub.prefs.last_place.get(&project);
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
        let add = Line {
            icon: Some("plus"),
            ..Line::new("Add a device…", |shell, window, cx| {
                shell.add_computer(window, cx)
            })
        };
        below(lines, [add])
    }

    pub fn profile_lines(&self, cx: &App) -> Vec<Line> {
        let At::New(Some(project)) = self.at else {
            return vec![];
        };
        let hub = self.hub.read(cx);
        if hub.index.state.agents_on().next().is_none() {
            let add = Line {
                icon: Some("puzzle"),
                ..Line::new("Add one…", |shell, window, cx| {
                    shell.go(At::Settings(Page::Extensions), window, cx);
                })
            };
            return below(vec![Line::note(NO_AGENTS)], vec![add]);
        }
        let now = meh_client::now_ms();
        let on = self.composer.start().on.as_ref();
        let place = match on {
            Some(Where::Computer { id }) => hub.device_name(*id),
            Some(on @ Where::Tag { .. }) => {
                format!("any {} device", compose::where_name(&hub.index, on))
            }
            _ => "any device".to_owned(),
        };
        let (candidates, hidden) = compose::candidates(&hub.index, project, on, now);
        let now_on = self.composer.start().profile;
        let past = self.usage_to_pick_by();
        let past = past.as_deref();
        let spent = |id| past.and_then(|past| usage::spent(&hub.index, &past.used, id, now));
        let mut lines = vec![];
        for candidate in candidates {
            let (id, harness) = (candidate.profile, candidate.harness);
            let on = now_on == Some(id);
            let used_last = candidate.used_last.then(|| "last used here".to_owned());
            let also = candidate.account.clone();
            let detail = [candidate.account, used_last.unwrap_or_default()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>();
            let line = Line {
                harness: Some(harness),
                detail: detail.join(", "),
                also,
                on,
                ..Line::default()
            };
            lines.push(if !candidate.signed_in {
                Line {
                    detail: key_refused(&hub.index, id)
                        .unwrap_or_else(|| format!("Not signed in on {place}")),
                    right: sign_ins::button(&hub.index.state.profiles[&id].account).into(),
                    title: candidate.name,
                    then: Some(then(move |shell, window, cx| {
                        shell.sign_in_to(id, window, cx)
                    })),
                    ..line
                }
            } else {
                let out = candidate.room.is_out();
                let meters = if out || on {
                    vec![]
                } else {
                    limits::meters(&hub.index.profile(id, now), now)
                };
                let right = match (&candidate.room, spent(id)) {
                    _ if on || !meters.is_empty() => String::new(),
                    (Room::PerUse, Some(spent)) => spent,
                    (room, _) => words::room(room, now),
                };
                Line {
                    title: candidate.name,
                    right,
                    meters,
                    off: out,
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
            let words = words::count(hidden as u64, "more profile");
            let are = if hidden == 1 { "is" } else { "are" };
            last.push(Line::default());
            last.push(Line {
                note: true,
                ..Line::new(
                    format!("{words} {are} in other groups."),
                    move |shell, window, cx| {
                        shell.go(At::Project(project), window, cx);
                    },
                )
            });
        }
        below(lines, last)
    }

    pub fn model_lines(&self, cx: &App) -> Vec<Line> {
        let (Some(profile), Some(choice)) = (self.profile(cx), self.choice(cx)) else {
            return vec![];
        };
        let index = &self.hub.read(cx).index;
        let offered = match self.at {
            At::Thread(thread) => index.threads.get(&thread).map_or(vec![], |listed| {
                agents::offered_on(index, listed.worker, profile)
            }),
            At::New(Some(project)) => self.composer.start().offered(index, project),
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
                shell.switch_model(&offer, window, cx)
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
            lines.push(effort_line(menu.efforts));
        }
        if !menu.more.is_empty() {
            let more = menu.more.into_iter().map(line).collect();
            lines.push(Line::default());
            lines.push(Line::opens("More models", more));
        }
        lines
    }

    pub fn render_model_notes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let profile = hub.index.state.profiles.get(&self.profile(cx)?)?;
        let elsewhere = harness::limits_seen_elsewhere(&profile.account);
        let running = matches!(self.at, At::Thread(thread)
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
            .text_size(px(12.))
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
                        .child(manage.hangs_right().text_size(px(12.))),
                )
            })
            .when(running, |notes| {
                notes.child("Changes apply from the next turn.")
            });
        Some(notes.into_any_element())
    }

    fn switch_model(&mut self, to: &Offer, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(words) = to.effort_changed() {
            self.cant(words, cx);
        }
        self.choose_model(to.choice.clone(), window, cx);
    }

    fn choose_model(&mut self, choice: ModelChoice, window: &mut Window, cx: &mut Context<Self>) {
        match self.at {
            At::Thread(thread) => {
                if self.choice(cx).as_ref() != Some(&choice) {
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

fn effort_line(efforts: Vec<Effort>) -> Line {
    let level = |effort: Effort| Line {
        on: effort.is_chosen,
        right: if effort.is_usual { "Default" } else { "" }.into(),
        ..Line::new(effort.name, move |shell, window, cx| {
            shell.choose_model(effort.choice.clone(), window, cx)
        })
    };
    let words = "Higher effort is more thorough, but it's slower and uses more.";
    let levels = [Line::note(words)].into_iter();
    Line {
        on: false,
        ..Line::opens(
            "Effort",
            levels.chain(efforts.into_iter().map(level)).collect(),
        )
    }
}
