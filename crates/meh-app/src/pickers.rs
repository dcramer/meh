use crate::{
    logos,
    look::look,
    over::{Line, then},
    shell::{At, Shell},
    ui,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    compose::{self, Place},
    limits, models,
    words::{self, Room},
};
use meh_link::{api::ThreadCommand, shared::Where};
use meh_proto::{
    event::ModelChoice,
    profile::{Account, Model},
};

impl Shell {
    pub fn project_lines(&self, typed: &str, cx: &App) -> Vec<Line> {
        let At::New(chosen) = self.at else {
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
                    on: Some(id) == chosen,
                    ..Line::new(project.name, move |shell, window, cx| {
                        shell.change_project(id, window, cx)
                    })
                }
            })
            .collect();
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.push(Line {
            icon: Some("folder-plus"),
            ..Line::new("Add a project…", |shell, window, cx| {
                shell.add_project(window, cx)
            })
        });
        lines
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
        let [anywhere, tags, computers] = compose::places(&hub.index, project, last);
        let mut lines = vec![Line::heading("Runs on")];
        lines.extend(computers.into_iter().map(line));
        lines.push(Line::default());
        if !anywhere.is_empty() || !tags.is_empty() {
            lines.extend(anywhere.into_iter().map(line));
            if !tags.is_empty() {
                lines.push(Line {
                    icon: Some("tag"),
                    ..Line::opens("With a tag", tags.into_iter().map(line).collect())
                });
            }
            lines.push(Line::default());
        }
        lines.push(Line {
            icon: Some("plus"),
            ..Line::new("Add a device…", |shell, window, cx| {
                shell.add_computer(window, cx)
            })
        });
        lines
    }

    pub fn profile_lines(&self, typed: &str, cx: &App) -> Vec<Line> {
        let At::New(Some(project)) = self.at else {
            return vec![];
        };
        let hub = self.hub.read(cx);
        let now = meh_client::now_ms();
        let on = self.composer.start.on.as_ref();
        let place = match on {
            Some(Where::Computer { id }) => hub.device_name(*id),
            Some(Where::Tag { tag }) => format!("any {tag} device"),
            _ => "any device".to_owned(),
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
        let mut lines = vec![];
        for candidate in candidates.into_iter().filter(matches) {
            let (id, harness) = (candidate.profile, candidate.harness);
            let on = now_on == Some(id);
            let used_last = candidate.used_last.then(|| "used last here".to_owned());
            let detail = [candidate.account, used_last.unwrap_or_default()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>();
            let line = Line {
                harness: Some(harness),
                detail: detail.join(", "),
                on,
                ..Line::default()
            };
            lines.push(if !candidate.signed_in {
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
                let meters = if out || on {
                    vec![]
                } else {
                    limits::meters(readings, now)
                };
                let right = match (&candidate.room, limits::spent(&self.past, id, now)) {
                    _ if on || !meters.is_empty() => String::new(),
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
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.push(Line {
            icon: Some("plus"),
            ..Line::new("Add a profile…", |shell, window, cx| {
                shell.add_profile(window, cx)
            })
        });
        if hidden > 0 {
            let words = words::count(hidden as u64, "more profile");
            let are = if hidden == 1 { "is" } else { "are" };
            lines.push(Line::default());
            lines.push(Line {
                note: true,
                ..Line::new(
                    format!("{words} {are} in other groups."),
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
        let all = self.models_of(profile);
        if all.is_empty() {
            let words = "The agent hasn't said which models it has yet.";
            return vec![Line::note(words)];
        }
        let quotas = &self.hub.read(cx).index.quotas;
        let readings = quotas.get(&profile).map_or(&[][..], |readings| readings);
        let now = meh_client::now_ms();
        let line = |model: &Model| {
            let room = Room::of_model(model, readings, now);
            let new = model.clone();
            Line {
                about: model.description.replace(" · ", ". "),
                right: room.say(now),
                off: room.is_out(),
                on: model.id == choice.model,
                ..Line::new(model.name.clone(), move |shell, _, cx| {
                    shell.switch_model(&new, cx)
                })
            }
        };
        let (newest, older) = models::newest_and_older(all);
        let numbered = |(at, model)| Line {
            key: (at < 9).then_some(at + 1),
            ..line(model)
        };
        let mut lines: Vec<_> = newest.into_iter().enumerate().map(numbered).collect();
        let chosen = all.iter().find(|model| model.id == choice.model);
        if let Some(model) = chosen.filter(|model| !model.efforts.is_empty()) {
            lines.push(Line::default());
            lines.push(effort_line(model, choice.effort.as_ref()));
        }
        if !older.is_empty() {
            lines.push(Line::default());
            lines.push(Line::opens(
                "More models",
                older.into_iter().map(line).collect(),
            ));
        }
        lines
    }

    pub fn render_model_notes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let profile = hub.index.state.profiles.get(&self.profile(cx)?)?;
        let on_plan = matches!(profile.account, Account::ChatGpt { .. });
        let running = matches!(self.at, At::Thread(thread)
            if hub.index.threads.get(&thread).is_some_and(|l| l.summary.running));
        if !on_plan && !running {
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
            .when(on_plan, |notes| {
                let manage = ui::button("manage-usage", "Manage usage", ui::Weight::Quiet, cx);
                let manage = manage.on_click(|_, _, cx| cx.open_url(words::CHATGPT_USAGE));
                notes.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("Using ChatGPT plan")
                        .child(manage.text_size(px(12.))),
                )
            })
            .when(running, |notes| {
                notes.child("Changes apply from the next turn.")
            });
        Some(notes.into_any_element())
    }

    fn switch_model(&mut self, new: &Model, cx: &mut Context<Self>) {
        let was = self.choice(cx).and_then(|choice| choice.effort);
        let effort = new.effort(was.as_deref());
        if let Some(words) = effort_changed(new, was.as_deref(), effort.as_deref()) {
            self.toast(words, None, cx);
        }
        let model = new.id.clone();
        self.choose_model(ModelChoice { model, effort }, cx);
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

fn effort_changed(model: &Model, was: Option<&str>, now: Option<&str>) -> Option<String> {
    let was = was.filter(|was| Some(*was) != now && !model.efforts.is_empty())?;
    let now = now.map_or_else(
        || "its default".to_owned(),
        |now| words::effort_name(now).to_lowercase(),
    );
    Some(format!(
        "{} has no {} effort, so it's on {now}.",
        model.name,
        words::effort_name(was).to_lowercase(),
    ))
}

fn effort_line(model: &Model, chosen: Option<&String>) -> Line {
    let usual = model.default_effort.as_ref();
    let now = chosen.or(usual);
    let level = |name: String, effort: Option<&String>| {
        let choice = ModelChoice {
            model: model.id.clone(),
            effort: effort.cloned(),
        };
        Line {
            on: effort == now,
            ..Line::new(name, move |shell, _, cx| {
                shell.choose_model(choice.clone(), cx)
            })
        }
    };
    let mut levels = vec![Line::note(
        "Higher effort is more thorough, but it's slower and uses more.",
    )];
    if usual.is_none() {
        levels.push(level("Default".into(), None));
    }
    levels.extend(model.efforts.iter().map(|effort| {
        let is_usual = usual == Some(effort);
        Line {
            right: if is_usual { "Default" } else { "" }.into(),
            ..level(words::effort_name(effort), Some(effort))
        }
    }));
    Line {
        on: false,
        ..Line::opens("Effort", levels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn model(usual: Option<&str>) -> Model {
        Model {
            id: "opus".into(),
            name: "Opus".into(),
            description: String::new(),
            efforts: vec!["low".into(), "xhigh".into()],
            default_effort: usual.map(str::to_owned),
            is_default: true,
            needs: None,
        }
    }

    fn levels(line: &Line) -> Vec<(&str, &str, bool)> {
        let levels = line.inside.iter().filter(|line| line.then.is_some());
        levels
            .map(|line| (line.title.as_str(), line.right.as_str(), line.on))
            .collect()
    }

    #[test]
    fn effort_can_go_back_to_what_the_agent_usually_does() {
        let line = effort_line(&model(None), None);
        assert_eq!(line.right, "Default");
        let all = [
            ("Default", "", true),
            ("Low", "", false),
            ("Extra high", "", false),
        ];
        assert_eq!(levels(&line), all);
        let line = effort_line(&model(None), Some(&"xhigh".into()));
        assert_eq!(line.right, "Extra high");
    }

    #[test]
    fn an_effort_the_new_model_lacks_is_never_dropped_quietly() {
        let says = |model: &Model, was| {
            let now = model.effort(Some(was));
            effort_changed(model, Some(was), now.as_deref())
        };
        assert_eq!(says(&model(None), "xhigh"), None);
        assert_eq!(
            says(&model(None), "max").unwrap(),
            "Opus has no max effort, so it's on its default."
        );
        assert_eq!(
            says(&model(Some("low")), "max").unwrap(),
            "Opus has no max effort, so it's on low."
        );
        let mut simple = model(None);
        simple.efforts.clear();
        assert_eq!(says(&simple, "max"), None, "there's nothing to be on");
    }

    #[test]
    fn an_agent_that_says_its_default_has_it_marked() {
        let line = effort_line(&model(Some("low")), None);
        assert_eq!(line.right, "Low");
        let all = [("Low", "Default", true), ("Extra high", "", false)];
        assert_eq!(levels(&line), all);
    }
}
