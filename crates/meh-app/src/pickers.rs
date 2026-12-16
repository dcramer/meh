use crate::{
    look::look,
    over::{Kind, Line, then},
    shell::{At, Shell},
    ui,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    compose::{self, Place},
    limits,
    words::{self, Room},
};
use meh_link::{api::ThreadCommand, shared::Where};
use meh_proto::{event::ModelChoice, profile::Account};

impl Shell {
    pub fn project_lines(&self, typed: &str, cx: &App) -> Vec<Line> {
        let At::New(here) = self.at else {
            return vec![];
        };
        let index = &self.hub.read(cx).index;
        let typed = typed.to_lowercase();
        let mut lines: Vec<_> = compose::projects(index)
            .into_iter()
            .filter(|project| project.name.to_lowercase().contains(typed.trim()))
            .map(|project| {
                let id = project.id;
                Line {
                    icon: Some("folder"),
                    detail: project.on.join(", "),
                    on: id == here,
                    ..Line::new(project.name, move |shell, window, cx| {
                        shell.change_project(id, window, cx)
                    })
                }
            })
            .collect();
        lines.push(Line {
            icon: Some("folder-plus"),
            ..Line::new("Add a project…", |shell, window, cx| {
                shell.add_project(window, cx)
            })
        });
        lines
    }

    pub fn computer_lines(&self, cx: &App) -> Vec<Line> {
        let At::New(project) = self.at else {
            return vec![];
        };
        let hub = self.hub.read(cx);
        let last = hub.prefs.last_worker.get(&project).copied();
        let line = |place: Place| {
            let on = place.on.clone();
            let icon = match on {
                Where::Anywhere => "globe",
                Where::Tag { .. } => "tag",
                Where::Computer { .. } => "server",
            };
            let base = Line {
                icon: Some(icon),
                title: place.name,
                on: self.composer.start.on.as_ref() == Some(&on),
                ..Line::default()
            };
            match place.refused {
                Some(why) => base.refused(why),
                None => Line {
                    detail: place.about,
                    then: Some(then(move |shell, window, cx| {
                        shell.composer.start.pick_place(on.clone());
                        shell.composer.choice = None;
                        shell.ask_for_models(window, cx);
                    })),
                    ..base
                },
            }
        };
        let [anywhere, tags, computers] =
            compose::places(&hub.index, project, self.composer.start.profile, last);
        let mut lines: Vec<_> = anywhere.into_iter().map(line).collect();
        if !tags.is_empty() {
            lines.push(Line::heading("Tags"));
            lines.extend(tags.into_iter().map(line));
        }
        lines.push(Line::heading("Computers"));
        lines.extend(computers.into_iter().map(line));
        lines.push(Line::default());
        lines.push(Line {
            icon: Some("plus"),
            ..Line::new("Add a computer…", |shell, window, cx| {
                shell.add_computer(window, cx)
            })
        });
        lines
    }

    pub fn profile_lines(&self, typed: &str, cx: &App) -> Vec<Line> {
        let At::New(project) = self.at else {
            return vec![];
        };
        let hub = self.hub.read(cx);
        let now = meh_client::now_ms();
        let project_name = meh_client::project_name(&hub.index, project);
        let on = self.composer.start.on.as_ref();
        let place = match on {
            Some(Where::Computer { id }) => hub.device_name(*id),
            Some(Where::Tag { tag }) => format!("any {tag} computer"),
            _ => "any computer".to_owned(),
        };
        let (candidates, hidden) = compose::candidates(&hub.index, project, on, now);
        let typed = typed.to_lowercase();
        let matches = |c: &compose::Candidate| {
            typed.split_whitespace().all(|word| {
                format!("{} {}", c.name, c.account)
                    .to_lowercase()
                    .contains(word)
            })
        };
        let now_on = self.composer.start.profile;
        let others: Vec<_> = candidates
            .into_iter()
            .filter(matches)
            .filter(|c| Some(c.profile) != now_on || !c.signed_in || c.refused.is_some())
            .collect();
        let mut lines = vec![];
        if !others.is_empty() {
            lines.push(Line::heading(format!("Also allowed in {project_name}")));
        }
        for candidate in others {
            let (id, harness) = (candidate.profile, candidate.harness);
            let on = now_on == Some(id);
            let default = if candidate.is_default {
                format!("default for {project_name}")
            } else {
                String::new()
            };
            let detail = [candidate.account, default]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>();
            let line = Line {
                harness: Some(harness),
                detail: detail.join(", "),
                on,
                ..Line::default()
            };
            lines.push(if let Some(why) = candidate.refused {
                Line {
                    title: candidate.name,
                    ..line
                }
                .refused(why)
            } else if !candidate.signed_in {
                Line {
                    detail: format!("Not signed in on {place}"),
                    right: "Sign in".into(),
                    title: candidate.name,
                    then: Some(then(move |shell, window, cx| {
                        shell.sign_in_to(id, window, cx)
                    })),
                    ..line
                }
            } else {
                let readings = hub.index.quotas.get(&id).map_or(&[][..], |all| all);
                let out = candidate.room.is_out();
                let meters = if out {
                    vec![]
                } else {
                    limits::meters(readings, now)
                };
                let right = match (&candidate.room, limits::spent(&self.past, id, now)) {
                    _ if !meters.is_empty() => String::new(),
                    (Room::PerUse, Some(spent)) => spent,
                    (room, _) => room.say(now),
                };
                Line {
                    title: candidate.name,
                    right,
                    meters,
                    off: out,
                    then: Some(then(move |shell, window, cx| {
                        shell.composer.start.pick_profile(id);
                        shell.composer.choice = None;
                        shell.ask_for_models(window, cx);
                    })),
                    ..line
                }
            });
        }
        lines.push(Line {
            icon: Some("plus"),
            ..Line::new("Add a profile…", |shell, window, cx| {
                shell.add_profile(window, cx)
            })
        });
        if hidden > 0 {
            let words = words::count(hidden as u64, "more profile");
            let (are, them) = if hidden == 1 {
                ("isn't", "it")
            } else {
                ("aren't", "them")
            };
            lines.push(Line::default());
            lines.push(Line {
                note: true,
                ..Line::new(
                    format!(
                        "{words} {are} allowed in {project_name}. Allow {them} in the project's settings."
                    ),
                    move |shell, window, cx| {
                        shell.go(At::Project(project), window, cx);
                    },
                )
            });
        }
        lines
    }

    pub fn search_profiles(&self, cx: &App) -> String {
        let count = self.hub.read(cx).index.state.profiles.len() as u64;
        format!("Search {}", words::count(count, "profile"))
    }

    pub fn model_lines(&self, cx: &App) -> Vec<Line> {
        let (Some(profile), Some(choice)) = (self.profile(cx), self.choice(cx)) else {
            return vec![];
        };
        let hub = self.hub.read(cx);
        let now = meh_client::now_ms();
        let readings = hub
            .index
            .quotas
            .get(&profile)
            .map_or(&[][..], |readings| readings);
        let shared = hub.index.state.profiles.get(&profile);
        let heading = shared.map(|p| Line {
            harness: Some(p.harness),
            ..Line::heading(format!(
                "{}, {}",
                p.name,
                words::account(p.harness, &p.account)
            ))
        });
        let mut lines: Vec<_> = heading.into_iter().collect();
        for model in self.models_of(profile) {
            let room = Room::of_model(model, readings, now);
            let new = model.clone();
            lines.push(Line {
                detail: model.description.replace(" · ", ". "),
                right: room.say(now),
                off: room.is_out(),
                on: model.id == choice.model,
                ..Line::new(model.name.clone(), move |shell, window, cx| {
                    let was = shell.choice(cx).and_then(|choice| choice.effort);
                    let effort = new.effort(was.as_deref());
                    if let (Some(was), Some(now)) = (&was, &effort)
                        && was != now
                    {
                        let words = format!(
                            "{} has no {} effort, so it's on {}.",
                            new.name,
                            words::effort_name(was),
                            words::effort_name(now)
                        );
                        shell.toast(words, None, cx);
                    }
                    shell.choose_model(
                        ModelChoice {
                            model: new.id.clone(),
                            effort,
                        },
                        cx,
                    );
                    shell.show_list(Kind::Models, None, window, cx);
                })
            });
        }
        if lines.len() < 2 {
            lines.push(Line::heading(
                "The agent hasn't said which models it has yet.",
            ));
        }
        lines
    }

    pub fn render_efforts(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (profile, choice) = (self.profile(cx)?, self.choice(cx)?);
        let model = self
            .models_of(profile)
            .iter()
            .find(|model| model.id == choice.model)?;
        if model.efforts.is_empty() {
            return None;
        }
        let now = choice
            .effort
            .clone()
            .or_else(|| model.default_effort.clone());
        let on_plan = self
            .hub
            .read(cx)
            .index
            .state
            .profiles
            .get(&profile)
            .is_some_and(|profile| matches!(profile.account, Account::ChatGpt { .. }));
        let id = model.id.clone();
        let choices = model.efforts.iter().enumerate().map(|(at, effort)| {
            let (model, picked) = (id.clone(), effort.clone());
            ui::choice(
                ("effort", at),
                words::effort_name(effort),
                now.as_ref() == Some(effort),
                cx,
            )
            .on_click(cx.listener(move |shell, _, _, cx| {
                shell.choose_model(
                    ModelChoice {
                        model: model.clone(),
                        effort: Some(picked.clone()),
                    },
                    cx,
                );
            }))
        });
        let running = matches!(self.at, At::Thread(thread)
            if self.hub.read(cx).index.threads.get(&thread).is_some_and(|l| l.summary.running));
        Some(
            div()
                .border_t_1()
                .border_color(look(cx).line)
                .px(px(9.))
                .pt(px(10.))
                .pb(px(6.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(ui::label(
                    if model.is_default && model.name.starts_with("Default") {
                        "Effort".to_owned()
                    } else {
                        format!("Effort for {}", model.name)
                    },
                    cx,
                ))
                .child(div().flex().flex_wrap().gap(px(2.)).children(choices))
                .when(on_plan, |efforts| {
                    let manage = ui::button("manage-usage", "Manage usage", ui::Weight::Quiet, cx);
                    let manage = manage.on_click(|_, _, cx| cx.open_url(words::CHATGPT_USAGE));
                    efforts.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(ui::quiet("Using ChatGPT plan", cx))
                            .child(manage),
                    )
                })
                .when(running, |efforts| {
                    efforts.child(
                        div()
                            .text_color(look(cx).faint)
                            .text_size(px(12.))
                            .child("Changes apply from the next turn."),
                    )
                })
                .into_any_element(),
        )
    }

    fn choose_model(&mut self, choice: ModelChoice, cx: &mut Context<Self>) {
        match self.at {
            At::Thread(thread) => {
                if self.choice(cx).as_ref() != Some(&choice) {
                    self.tell(
                        thread,
                        ThreadCommand::Choose {
                            choice: choice.clone(),
                        },
                        cx,
                    );
                    self.hub.update(cx, |hub, _| {
                        if let Some(listed) = hub.index.threads.get_mut(&thread) {
                            listed.summary.choice = choice;
                        }
                    });
                }
            }
            At::New(_) => self.composer.choice = Some(choice),
            _ => {}
        }
        cx.notify();
    }
}
