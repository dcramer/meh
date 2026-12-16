//! Settings: five pages, and one for each project. Everything saves as you change it.
//! What's shared goes to the gateway; how this app looks stays here (GW27).

use crate::{
    look::look,
    names::{self, Named as _},
    over::{Line, then},
    setup::text,
    shell::{At, Shell, heading, sentence},
    ui::{self, Ring as _, Weight, mono},
    usage::page,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{Input, InputEvent, InputState},
    *,
};
use meh_client::{
    compose::{self, Presence},
    prefs::{Look, Motion},
    sidebar::Page,
    words::{self, Room},
};
use meh_link::{
    api::{NewCode, UsageReport, WorkerCommand},
    client,
    pairing::DeviceKind,
    place,
    shared::{Archiving, McpServer, Op, Rule, Setup, Where},
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId},
    profile::{Account, Harness},
    thread::Mark,
};
use std::collections::{BTreeMap, BTreeSet};

const HOUR: u64 = 60 * 60 * 1000;
const DAY: u64 = 24 * HOUR;

/// What the open page needs that isn't shared state. Gone when you leave it.
#[derive(Default)]
pub struct Fields {
    held: BTreeMap<String, Entity<InputState>>,
    all_profiles: bool,
    pub usage: Option<Vec<UsageReport>>,
    /// The debug report so far, and how many computers have yet to answer.
    pub report: Option<(Vec<String>, usize)>,
    pub usage_waiting: usize,
    pub github: BTreeMap<DeviceId, Result<String, String>>,
    /// To add another app with, and who was here before it.
    code: Option<(NewCode, BTreeSet<DeviceId>)>,
}

type Save = std::rc::Rc<dyn Fn(&mut Shell, String, &mut Context<Shell>)>;

impl Shell {
    pub fn arrive_at_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.at {
            At::Usage => self.ask_usage(window, cx),
            At::Settings(Page::GitHub) => self.ask_github(window, cx),
            // For what new threads start with, and to call it by its name.
            At::Settings(Page::Profiles) => {
                let index = &self.hub.read(cx).index;
                let ready = |&profile: &ProfileId| {
                    let mut online = index.workers.iter().filter(|(_, info)| info.online);
                    let can = |worker| compose::is_signed_in(index, worker, profile);
                    let (&worker, _) = online.find(|(worker, _)| can(**worker))?;
                    Some((profile, worker))
                };
                let ready: Vec<_> = index.state.profiles.keys().filter_map(ready).collect();
                for (profile, worker) in ready {
                    self.ask_for_models_of(profile, worker, window, cx);
                }
            }
            _ => {}
        }
    }

    fn change(&self, op: Op, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| hub.change(vec![op], cx));
    }

    /// A field that saves when you leave it or press Enter.
    fn saved_field(
        &mut self,
        key: &str,
        value: &str,
        placeholder: &'static str,
        save: impl Fn(&mut Self, String, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Input {
        if let Some(field) = self.fields.held.get(key) {
            return Input::new(field);
        }
        let value = value.to_owned();
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(value.clone())
        });
        let save: Save = std::rc::Rc::new(save);
        let mut last = value;
        cx.subscribe_in(&field, window, move |shell, field, event, _, cx| {
            if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                let now = field.read(cx).value().trim().to_owned();
                if now != last {
                    last.clone_from(&now);
                    save(shell, now, cx);
                }
            }
        })
        .detach();
        let input = Input::new(&field);
        self.fields.held.insert(key.to_owned(), field);
        input
    }

    pub fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let at = self.at;
        let tabs = Page::ALL.map(|page| {
            let on = at == At::Settings(page)
                || (page == Page::Projects && matches!(at, At::Project(_)));
            ui::choice(page.name(), page.name(), on, cx).on_click(
                cx.listener(move |shell, _, window, cx| shell.go(At::Settings(page), window, cx)),
            )
        });
        // The sidebar lists them, unless it's hidden.
        let tabs = self.kept.sidebar_hidden.then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap(px(2.))
                .ml(px(-10.))
                .children(tabs)
                .into_any_element()
        });
        let mut content: Vec<_> = tabs.into_iter().collect();
        content.extend(match at {
            At::Settings(Page::General) => self.render_general(cx),
            At::Settings(Page::Profiles) => self.render_profiles(cx),
            At::Settings(Page::Projects) => self.render_projects(cx),
            At::Settings(Page::Devices) => self.render_devices(cx),
            At::Settings(Page::GitHub) => self.render_github_page(cx),
            At::Project(project) => self.render_project(project, window, cx),
            _ => vec![],
        });
        page(format!("{at:?}"), content)
    }

    fn render_general(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let prefs = &self.hub.read(cx).prefs;
        let (now, motion, notify) = (prefs.look, prefs.motion, prefs.notify);
        let looks = [
            (Look::System, "Same as the system"),
            (Look::Dark, "Dark"),
            (Look::Light, "Light"),
        ];
        let looks = looks.map(|(value, name)| {
            ui::choice(name, name, now == value, cx).on_click(cx.listener(
                move |shell, _, _, cx| {
                    shell.hub.update(cx, |hub, cx| hub.set_look(value, cx));
                },
            ))
        });
        let motions = [
            (Motion::System, "Same as the system"),
            (Motion::Less, "Less"),
        ];
        let motions = motions.map(|(value, name)| {
            ui::choice(("motion", value as usize), name, motion == value, cx).on_click(cx.listener(
                move |shell, _, _, cx| {
                    shell.hub.update(cx, |hub, cx| {
                        hub.set_motion(cx, |prefs| prefs.motion = value)
                    });
                },
            ))
        });
        let toggle = |id: &'static str,
                      words: &'static str,
                      on: bool,
                      flip: fn(&mut meh_client::prefs::Notify),
                      cx: &mut Context<Self>| {
            setting(
                words,
                "",
                ui::switch(id, words, on, cx).on_click(cx.listener(move |shell, _, _, cx| {
                    shell.hub.update(cx, |hub, cx| {
                        hub.remember(cx, |prefs| flip(&mut prefs.notify))
                    });
                })),
                cx,
            )
        };
        vec![
            heading("General").into_any_element(),
            setting(
                "Look",
                "",
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(2.))
                    .ml(px(-10.))
                    .children(looks),
                cx,
            ),
            setting(
                "Motion",
                "",
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(2.))
                    .ml(px(-10.))
                    .children(motions),
                cx,
            ),
            section("Notify me when a thread", cx),
            toggle(
                "needs-you",
                "Needs an answer",
                notify.needs_you,
                |n| n.needs_you = !n.needs_you,
                cx,
            ),
            toggle(
                "failed",
                "Stops with an error",
                notify.failed,
                |n| n.failed = !n.failed,
                cx,
            ),
            toggle(
                "finished",
                "Finishes",
                notify.finished,
                |n| n.finished = !n.finished,
                cx,
            ),
            text(
                "Each notification goes to one device: the one you used last.",
                cx,
            )
            .into_any_element(),
            section("About", cx),
            setting("Version", "", env!("CARGO_PKG_VERSION"), cx),
        ]
    }

    fn render_profiles(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let now = meh_client::now_ms();
        let mut content = vec![
            heading("Profiles").into_any_element(),
            text(
                "An agent and its account. Add a ChatGPT plan or an API key once, and every computer can use it. Claude subscriptions are signed in to on each computer.",
                cx,
            )
            .into_any_element(),
        ];
        for (at, (&id, profile)) in hub.index.state.profiles.iter().enumerate() {
            let readings = hub
                .index
                .quotas
                .get(&id)
                .map_or(&[][..], |readings| readings);
            let places: Vec<_> = hub
                .index
                .workers
                .iter()
                .filter(|(_, info)| info.profiles.contains(&id))
                .map(|(worker, _)| hub.device_name(*worker))
                .collect();
            let shared = profile.account.is_shared();
            let nowhere = places.is_empty();
            let places = match (&profile.account, places.is_empty()) {
                (Account::ChatGpt { .. }, true) => "Not signed in any more.".into(),
                (_, true) if shared => "No computer can use it now.".into(),
                (_, true) => "Not signed in anywhere.".into(),
                (_, false) if shared => {
                    format!("Kept by your gateway, for {}.", list(&places))
                }
                (_, false) => format!("Signed in on {}.", list(&places)),
            };
            let who = words::account(profile.harness, &profile.account);
            let choice = profile
                .choice
                .as_ref()
                .map(|choice| words::choice(choice, self.models_of(id)))
                // Claude calls it "Default (recommended)", which isn't part of a sentence.
                .map(|words| match words.split_once(", ") {
                    Some((name, rest)) if name.starts_with("Default") => {
                        format!("the default model, {rest}")
                    }
                    None if words.starts_with("Default") => "the default model".into(),
                    _ => words,
                });
            let limit = profile
                .runs_on
                .as_ref()
                .map(|tag| format!("Only runs on {tag} computers."));
            let detail = [
                Some(places),
                limit,
                choice.map(|choice| format!("Starts with {choice}.")),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
            content.push(
                row(cx)
                    .items_start()
                    .child(
                        ui::tile(profile.harness, &look)
                            .size(px(28.))
                            .rounded(px(6.))
                            .text_size(px(12.)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(profile.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_color(look.quiet)
                                            .child(who),
                                    ),
                            )
                            .child(ui::quiet(detail.join(" "), cx)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(13.))
                            .text_color(look.quiet)
                            .pt(px(4.))
                            .child(Room::of(profile, readings, now).say(now)),
                    )
                    .when(nowhere, |row| {
                        let sign_in = ui::button(("sign-in", at), "Sign in", Weight::Plain, cx);
                        row.child(sign_in.on_click(cx.listener(move |shell, _, window, cx| {
                            shell.sign_in_to(id, window, cx)
                        })))
                    })
                    .child(
                        ui::more(("profile", at), &self.spots, &self.holes, cx)
                            .bg(look.raise)
                            .on_click(cx.listener(move |shell, _, window, cx| {
                                let at = shell.spots.menu(("profile", at));
                                shell.show_profile_menu(id, at, window, cx)
                            })),
                    )
                    .into_any_element(),
            );
        }
        content.push(
            div()
                .flex()
                .gap(px(8.))
                .pt(px(8.))
                .child(
                    add("add-profile", "Add a profile", cx).on_click(
                        cx.listener(|shell, _, window, cx| shell.add_profile(window, cx)),
                    ),
                )
                .child(
                    ui::button("usage", "See all usage", Weight::Quiet, cx)
                        .h(px(28.))
                        .px(px(10.))
                        .text_color(look.quiet)
                        .on_click(
                            cx.listener(|shell, _, window, cx| shell.go(At::Usage, window, cx)),
                        ),
                )
                .into_any_element(),
        );
        content
    }

    fn show_profile_menu(
        &mut self,
        id: ProfileId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.hub.read(cx).index.state.profiles.get(&id).cloned() else {
            return;
        };
        let (rename, remove) = (profile.name.clone(), profile.name.clone());
        let mut lines = vec![Line::new("Rename", move |shell, window, cx| {
            shell.ask_for(
                "Rename this profile",
                &rename,
                "Rename",
                move |shell, name, _, cx| {
                    shell.change(Op::ProfileName { id, name }, cx);
                },
                window,
                cx,
            );
        })];
        if matches!(profile.account, Account::ChatGpt { .. }) {
            lines.push(Line::new("Sign in again", move |shell, window, cx| {
                shell.sign_in_to(id, window, cx)
            }));
            lines.push(Line::new("Manage usage in ChatGPT", |_, _, cx| {
                cx.open_url(words::CHATGPT_USAGE)
            }));
        }
        // Before the long lists, or you'd have to look for it.
        let kept = match profile.account {
            Account::ChatGpt { .. } => "Your gateway signs out of ChatGPT.",
            Account::ApiKey { .. } => "Your gateway deletes its copy of the key.",
            Account::Subscription { .. } => "The account stays signed in on your computers.",
        };
        let harness = profile.harness;
        let mut all = self.hub.read(cx).index.state.profiles.iter();
        let is_last = !all.any(|(other, its)| *other != id && its.harness == harness);
        let agent = if is_last {
            format!(
                " It's your last profile for {}, so meh removes its own copy of that too.",
                harness.name()
            )
        } else {
            String::new()
        };
        lines.push(Line {
            danger: true,
            ..Line::new("Remove…", move |shell, window, cx| {
                shell.confirm(
                    format!("Remove {remove}?"),
                    format!("Threads that use it can't take new turns. {kept}{agent}"),
                    "Remove profile",
                    then(move |shell, _, cx| {
                        shell.change(Op::ProfileGone { id }, cx);
                        if is_last {
                            shell.remove_agent(harness, cx);
                        }
                    }),
                    window,
                    cx,
                );
            })
        });
        // Keeps work on work machines (WR9).
        lines.push(Line::default());
        lines.push(Line::heading("Runs on"));
        let limit = |tag: Option<String>, words: String| Line {
            on: profile.runs_on == tag,
            ..Line::new(words, move |shell, _, cx| {
                shell.change(
                    Op::ProfileRunsOn {
                        id,
                        tag: tag.clone(),
                    },
                    cx,
                )
            })
        };
        lines.push(limit(None, "Any computer".into()));
        let mut tags = compose::all_tags(&self.hub.read(cx).index);
        // Still what it's limited to, even if no computer has it now.
        tags.extend(profile.runs_on.clone());
        lines.extend(
            tags.into_iter()
                .map(|tag| limit(Some(tag.clone()), format!("Only {tag} computers"))),
        );
        // The default model for new threads (MS2).
        let models = self.models_of(id).to_vec();
        if !models.is_empty() {
            lines.push(Line::default());
            lines.push(Line::heading("New threads start with"));
            for model in models {
                let on = profile
                    .choice
                    .as_ref()
                    .is_some_and(|choice| choice.model == model.id);
                let choice = meh_proto::event::ModelChoice {
                    model: model.id.clone(),
                    effort: model.effort(
                        profile
                            .choice
                            .as_ref()
                            .and_then(|choice| choice.effort.as_deref()),
                    ),
                };
                lines.push(Line {
                    on,
                    ..Line::new(model.name, move |shell, _, cx| {
                        shell.change(
                            Op::ProfileChoice {
                                id,
                                choice: Some(choice.clone()),
                            },
                            cx,
                        );
                    })
                });
            }
        }
        self.show_menu(at, lines, window, cx);
    }

    fn render_projects(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let mut content = vec![heading("Projects").into_any_element()];
        for (at, (&id, project)) in hub.index.state.projects.iter().enumerate() {
            content.push(
                row(cx)
                    .id(("project", at))
                    .role(Role::Link)
                    .named(project.name.clone())
                    .tab_index(0)
                    .mx(px(-12.))
                    .px(px(12.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|style| style.bg(look(cx).raise))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(project.name.clone()),
                            )
                            .child(ui::quiet(self.where_checked_out(id, cx), cx)),
                    )
                    .child(ui::icon("chevron-right").text_color(look(cx).faint))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.go(At::Project(id), window, cx)
                    }))
                    .into_any_element(),
            );
        }
        content.push(
            add("add-project-here", "Add a project", cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.add_project(window, cx)))
                .into_any_element(),
        );
        content
    }

    fn where_checked_out(&self, project: ProjectId, cx: &App) -> String {
        let hub = self.hub.read(cx);
        let places: Vec<_> = hub
            .index
            .workers
            .iter()
            .filter(|(_, info)| info.projects.contains(&project))
            .map(|(worker, _)| hub.device_name(*worker))
            .collect();
        if places.is_empty() {
            return "Not checked out anywhere yet. Its first thread clones it.".into();
        }
        format!("Checked out on {}.", list(&places))
    }

    fn render_project(
        &mut self,
        id: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let Some(project) = hub.index.state.projects.get(&id).cloned() else {
            return vec![];
        };
        let profiles: Vec<_> = hub
            .index
            .state
            .profiles
            .iter()
            .map(|(id, profile)| (*id, profile.clone()))
            .collect();
        let mut content = vec![
            heading(project.name.clone()).into_any_element(),
            text(self.where_checked_out(id, cx), cx).into_any_element(),
        ];
        content.extend(
            project
                .remote
                .clone()
                .map(|remote| mono(remote).text_color(look.quiet).into_any_element()),
        );

        let name = self.saved_field(
            "name",
            &project.name,
            "",
            move |shell, name, cx| {
                if !name.is_empty() {
                    shell.change(Op::Project { id, name }, cx);
                }
            },
            window,
            cx,
        );
        content.push(setting(
            "Name",
            "",
            names::field("Name", name.aria_label("Name")),
            cx,
        ));

        self.render_runs_on(id, project.runs_on.as_ref(), &mut content, cx);
        content.push(section("Profiles", cx));
        let everyone = project.allowed.is_empty();
        let is_allowed = |profile: &ProfileId| everyone || project.allowed.contains(profile);
        let default = profiles
            .iter()
            .find(|(profile, _)| project.profile == Some(*profile));
        let (tile, words) = match default {
            Some((_, shared)) => (
                Some(ui::tile(shared.harness, &look).into_any_element()),
                shared.name.clone(),
            ),
            None => (None, "The one you used last".into()),
        };
        content.push(setting(
            "Default",
            "",
            ui::select("default-profile", tile, words, &self.spots, cx).on_click(cx.listener(
                move |shell, _, window, cx| shell.show_default_profile_menu(id, window, cx),
            )),
            cx,
        ));
        let hidden = profiles
            .iter()
            .filter(|(profile, _)| !is_allowed(profile))
            .count();
        let ids: Vec<_> = profiles.iter().map(|(id, _)| *id).collect();
        let mut rows = vec![];
        for (at, (profile, shared)) in profiles.iter().enumerate() {
            let (profile, allowed) = (*profile, is_allowed(profile));
            if !allowed && !self.fields.all_profiles {
                continue;
            }
            let all = ids.clone();
            rows.push(
                div()
                    .id(("allowed-row", at))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(28.))
                    .cursor_pointer()
                    .child(ui::checkbox(
                        ("allowed", at),
                        format!("Allow {}", shared.name),
                        allowed,
                        cx,
                    ))
                    .child(ui::tile(shared.harness, &look))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(shared.name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ml(px(-4.))
                            .text_color(look.quiet)
                            .text_size(px(13.))
                            .child(words::account(shared.harness, &shared.account)),
                    )
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.allow(id, profile, !allowed, &all, everyone, cx)
                    }))
                    .into_any_element(),
            );
        }
        if hidden > 0 && !self.fields.all_profiles {
            let are = if hidden == 1 { "isn't" } else { "aren't" };
            let words = words::count(hidden as u64, "other profile");
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(ui::quiet(format!("{words} {are} allowed here."), cx))
                    .child(
                        ui::button("show-all", "Show all", Weight::Quiet, cx).on_click(
                            cx.listener(|shell, _, _, cx| {
                                shell.fields.all_profiles = true;
                                cx.notify();
                            }),
                        ),
                    )
                    .into_any_element(),
            );
        }
        content.push(setting(
            "Allowed",
            "",
            div().w_full().flex().flex_col().gap(px(4.)).children(rows),
            cx,
        ));

        self.render_worktrees(id, &project.setup, &mut content, window, cx);
        self.render_archiving(id, &project.archiving, &mut content, cx);
        self.render_rules(id, &project.rules, &mut content, window, cx);
        self.render_servers(id, &project.servers, &mut content, cx);

        content.push(section("Subthreads", cx));
        let limits = project.limits;
        for (words, now, deep, choices) in [
            (
                "At once, in one thread",
                limits.subthreads,
                false,
                [2, 6, 12, 24],
            ),
            ("Levels deep", limits.depth, true, [1, 2, 3, 4]),
        ] {
            let button = ui::select(words, None, now.to_string(), &self.spots, cx).on_click(
                cx.listener(move |shell, _, window, cx| {
                    let lines = choices.map(|count: u32| Line {
                        on: now == count,
                        ..Line::new(count.to_string(), move |shell, _, cx| {
                            let projects = &shell.hub.read(cx).index.state.projects;
                            let mut limits = projects
                                .get(&id)
                                .map(|p| p.limits.clone())
                                .unwrap_or_default();
                            *(if deep {
                                &mut limits.depth
                            } else {
                                &mut limits.subthreads
                            }) = count;
                            shell.change(Op::ProjectLimits { id, limits }, cx);
                        })
                    });
                    let at = shell.spots.under(words);
                    shell.show_menu(at, lines.into(), window, cx);
                }),
            );
            content.push(setting(words, "", button, cx));
        }

        let name = project.name;
        content.push(
            div()
                .pt(px(18.))
                .flex()
                .child(ui::button("remove-project", "Remove this project", Weight::Plain, cx).text_color(look.failed).on_click(cx.listener(
                    move |shell, _, window, cx| {
                        shell.confirm(
                            format!("Remove {name}?"),
                            "It leaves meh on every device. Its folders stay where they are, and so do its threads' branches.",
                            "Remove project",
                            then(move |shell, window, cx| {
                                shell.change(Op::ProjectGone { id }, cx);
                                shell.go(At::Settings(Page::Projects), window, cx);
                            }),
                            window,
                            cx,
                        );
                    },
                )))
                .into_any_element(),
        );
        content
    }

    /// Where new threads start (WR5).
    fn render_runs_on(
        &self,
        id: ProjectId,
        now: Option<&Where>,
        content: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let words = now.map_or_else(
            || "The computer you used last".to_owned(),
            |on| compose::where_words(index, on),
        );
        let button = ui::select("runs-on", None, words, &self.spots, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                shell.show_runs_on_menu(id, shell.spots.under("runs-on"), window, cx);
            },
        ));
        content.push(section("Runs on", cx));
        content.push(setting("Default", "", button, cx));
    }

    fn show_runs_on_menu(
        &mut self,
        id: ProjectId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let now = index
            .state
            .projects
            .get(&id)
            .and_then(|project| project.runs_on.clone());
        let line = |on: Option<Where>, words: String| Line {
            on: now == on,
            ..Line::new(words, move |shell, _, cx| {
                shell.change(Op::ProjectRunsOn { id, on: on.clone() }, cx)
            })
        };
        let mut lines = vec![
            line(None, "The computer you used last".into()),
            line(Some(Where::Anywhere), "Anywhere".into()),
            Line::heading("Anywhere tagged"),
        ];
        lines.extend(
            compose::all_tags(index)
                .into_iter()
                .map(|tag| line(Some(Where::Tag { tag: tag.clone() }), tag)),
        );
        lines.push(Line::heading("One computer"));
        lines.extend(
            compose::computers(index, id, None)
                .into_iter()
                .map(|computer| {
                    line(
                        Some(Where::Computer {
                            id: computer.worker,
                        }),
                        computer.name,
                    )
                }),
        );
        self.show_menu(at, lines, window, cx);
    }

    fn show_default_profile_menu(
        &mut self,
        id: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &self.hub.read(cx).index.state;
        let Some(project) = state.projects.get(&id) else {
            return;
        };
        let line = |profile: Option<ProfileId>, words: String| Line {
            on: project.profile == profile,
            ..Line::new(words, move |shell, _, cx| {
                shell.change(Op::ProjectProfile { id, profile }, cx)
            })
        };
        let mut lines = vec![line(None, "The one you used last".into())];
        // Only what the picker would offer.
        let allowed = state
            .profiles
            .iter()
            .filter(|(id, _)| project.allowed.is_empty() || project.allowed.contains(id));
        lines.extend(allowed.map(|(id, profile)| Line {
            harness: Some(profile.harness),
            ..line(Some(*id), profile.name.clone())
        }));
        let at = self.spots.under("default-profile");
        self.show_menu(at, lines, window, cx);
    }

    fn allow(
        &mut self,
        id: ProjectId,
        profile: ProfileId,
        allowed: bool,
        all: &[ProfileId],
        everyone: bool,
        cx: &mut Context<Self>,
    ) {
        // Nobody listed means everybody. So the first one turned off lists the others.
        let ops: Vec<_> = if everyone {
            all.iter()
                .filter(|other| **other != profile)
                .map(|other| Op::ProjectAllows {
                    id,
                    profile: *other,
                    allowed: true,
                })
                .collect()
        } else {
            vec![Op::ProjectAllows {
                id,
                profile,
                allowed,
            }]
        };
        let left = self
            .hub
            .read(cx)
            .index
            .state
            .projects
            .get(&id)
            .map_or(0, |project| project.allowed.len());
        if !allowed && ((everyone && all.len() == 1) || (!everyone && left == 1)) {
            return self.toast("A project needs at least one profile.", None, cx);
        }
        self.hub.update(cx, |hub, cx| hub.change(ops, cx));
    }

    fn render_worktrees(
        &mut self,
        id: ProjectId,
        setup: &Setup,
        content: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        content.push(section("New worktrees", cx));
        let set = move |change: fn(&mut Setup, String)| {
            move |shell: &mut Self, value: String, cx: &mut Context<Self>| {
                let mut setup = shell
                    .hub
                    .read(cx)
                    .index
                    .state
                    .projects
                    .get(&id)
                    .map(|p| p.setup.clone())
                    .unwrap_or_default();
                change(&mut setup, value);
                shell.change(Op::ProjectSetup { id, setup }, cx);
            }
        };
        let script = self.saved_field(
            "script",
            setup.script.as_deref().unwrap_or(""),
            "scripts/setup.sh",
            set(|setup, text| {
                setup.script = (!text.is_empty()).then_some(text);
            }),
            window,
            cx,
        );
        let copy = self.saved_field(
            "copy",
            &setup.copy.join(", "),
            ".env, target/",
            set(|setup, text| {
                setup.copy = text
                    .split(',')
                    .map(|part| part.trim().to_owned())
                    .filter(|part| !part.is_empty())
                    .collect();
            }),
            window,
            cx,
        );
        let cleanup = self.saved_field(
            "cleanup",
            setup.cleanup.as_deref().unwrap_or(""),
            "docker compose down",
            set(|setup, text| {
                setup.cleanup = (!text.is_empty()).then_some(text);
            }),
            window,
            cx,
        );
        for (name, detail, input) in [
            (
                "Setup script",
                "Runs in each new worktree before the agent starts.",
                script,
            ),
            (
                "Copy from checkout",
                "Files git doesn't carry, separated by commas.",
                copy,
            ),
            (
                "Cleanup script",
                "Runs before a worktree is deleted.",
                cleanup,
            ),
        ] {
            let input = input.font_family(crate::look::MONO).aria_label(name);
            content.push(setting(name, detail, names::field(name, input), cx));
        }
    }

    fn render_archiving(
        &self,
        id: ProjectId,
        archiving: &Archiving,
        content: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        content.push(section("Archiving", cx));
        content.push(
            text(
                "Archiving only hides a thread, and you can always bring it back.",
                cx,
            )
            .into_any_element(),
        );
        type Field = fn(&mut Archiving) -> &mut Option<u64>;
        let rows: [(&str, &str, Option<u64>, Field); 3] = [
            (
                "Merged",
                "Once its pull request is merged.",
                archiving.merged_after_ms,
                |a| &mut a.merged_after_ms,
            ),
            (
                "Closed",
                "Once its pull request is closed without merging.",
                archiving.closed_after_ms,
                |a| &mut a.closed_after_ms,
            ),
            (
                "Nothing to keep",
                "With no changes and no pull request.",
                archiving.empty_after_ms,
                |a| &mut a.empty_after_ms,
            ),
        ];
        for (name, detail, now, field) in rows {
            let button = ui::select(name, None, after(now), &self.spots, cx).on_click(cx.listener(
                move |shell, _, window, cx| {
                    let choices = [Some(HOUR), Some(DAY), Some(3 * DAY), Some(7 * DAY), None];
                    let lines = choices.map(|value| Line {
                        on: now == value,
                        ..Line::new(after(value), move |shell, _, cx| {
                            let projects = &shell.hub.read(cx).index.state.projects;
                            let mut archiving = projects
                                .get(&id)
                                .map(|p| p.archiving.clone())
                                .unwrap_or_default();
                            *field(&mut archiving) = value;
                            shell.change(Op::ProjectArchiving { id, archiving }, cx);
                        })
                    });
                    let at = shell.spots.under(name);
                    shell.show_menu(at, lines.into(), window, cx);
                },
            ));
            content.push(setting(name, detail, button, cx));
        }
    }

    /// A short note under a result, at the moment it matters (JS3).
    fn render_rules(
        &mut self,
        id: ProjectId,
        rules: &[Rule],
        content: &mut Vec<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        content.push(section("Reminders", cx));
        content.push(
            text(
                "When the agent changes a file that matches, it gets the note right then.",
                cx,
            )
            .into_any_element(),
        );
        let save = |shell: &mut Self,
                    id: ProjectId,
                    change: &dyn Fn(&mut Vec<Rule>),
                    cx: &mut Context<Self>| {
            let mut rules = shell
                .hub
                .read(cx)
                .index
                .state
                .projects
                .get(&id)
                .map(|p| p.rules.clone())
                .unwrap_or_default();
            change(&mut rules);
            shell.change(Op::ProjectRules { id, rules }, cx);
        };
        for (at, rule) in rules.iter().enumerate() {
            // Named by what they say, so removing one doesn't shift the others' text.
            let key = format!("{}-{}", rule.when, rule.note);
            let when = self.saved_field(
                &format!("when-{at}-{key}"),
                &rule.when,
                "migrations/**",
                move |shell, text, cx| {
                    save(
                        shell,
                        id,
                        &|rules| {
                            if let Some(rule) = rules.get_mut(at) {
                                rule.when.clone_from(&text)
                            }
                        },
                        cx,
                    );
                },
                window,
                cx,
            );
            let note = self.saved_field(
                &format!("note-{at}-{key}"),
                &rule.note,
                "Run make check-migrations.",
                move |shell, text, cx| {
                    save(
                        shell,
                        id,
                        &|rules| {
                            if let Some(rule) = rules.get_mut(at) {
                                rule.note.clone_from(&text)
                            }
                        },
                        cx,
                    );
                },
                window,
                cx,
            );
            content.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .w(px(200.))
                            .flex_none()
                            .child(when.font_family(crate::look::MONO).aria_label("Files"))
                            .children(names::spot("Files")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .child(note.aria_label("Note"))
                            .children(names::spot("Note")),
                    )
                    .child(
                        ui::icon_button(("remove-rule", at), "x", "Remove", &self.holes, cx)
                            .on_click(cx.listener(move |shell, _, _, cx| {
                                save(
                                    shell,
                                    id,
                                    &|rules| {
                                        if at < rules.len() {
                                            drop(rules.remove(at))
                                        }
                                    },
                                    cx,
                                );
                            })),
                    )
                    .into_any_element(),
            );
        }
        content.push(
            add("add-rule", "Add a reminder", cx)
                .on_click(cx.listener(move |shell, _, _, cx| {
                    save(
                        shell,
                        id,
                        &|rules| {
                            rules.push(Rule {
                                when: "**".into(),
                                note: String::new(),
                            })
                        },
                        cx,
                    );
                }))
                .into_any_element(),
        );
    }

    fn render_servers(
        &self,
        id: ProjectId,
        servers: &BTreeMap<String, McpServer>,
        content: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let look = look(cx);
        content.push(section("MCP servers", cx));
        content.push(text("Started next to the agent, on the computer the thread runs on. Your gateway keeps their secrets, so you set each one once.", cx).into_any_element());
        for (at, (name, server)) in servers.iter().enumerate() {
            let what = match server {
                McpServer::Command { command, args, .. } => {
                    [std::slice::from_ref(command), args].concat().join(" ")
                }
                McpServer::Http { url, .. } => url.clone(),
            };
            let secrets: Vec<String> = match server {
                McpServer::Command { secrets, .. } => secrets.clone(),
                McpServer::Http { secrets, .. } => secrets.values().cloned().collect(),
            };
            let (own, server) = (name.clone(), server.clone());
            content.push(
                row(cx)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                            .child(mono(what).truncate().text_color(look.quiet)),
                    )
                    .child(
                        ui::more(("server", at), &self.spots, &self.holes, cx)
                            .bg(look.raise)
                            .on_click(cx.listener(move |shell, _, window, cx| {
                                shell.show_server_menu(
                                    id,
                                    own.clone(),
                                    server.clone(),
                                    secrets.clone(),
                                    shell.spots.menu(("server", at)),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .into_any_element(),
            );
        }
        content.push(
            add("add-server", "Add a server", cx)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.ask_for(
                        "What does it run? A command, or a URL.",
                        "",
                        "Add server",
                        move |shell, typed, _, cx| match read_server(&typed) {
                            Some((name, server)) => {
                                let projects = &shell.hub.read(cx).index.state.projects;
                                let taken = |name: &String| {
                                    projects
                                        .get(&id)
                                        .is_some_and(|project| project.servers.contains_key(name))
                                };
                                let mut names = std::iter::once(name.clone())
                                    .chain((2..).map(|n| format!("{name}-{n}")));
                                let name = names.find(|name| !taken(name)).unwrap_or(name.clone());
                                shell.change(
                                    Op::ProjectServer {
                                        id,
                                        name,
                                        server: Some(server),
                                    },
                                    cx,
                                );
                            }
                            None => shell.toast("That isn't a command or a URL.", None, cx),
                        },
                        window,
                        cx,
                    );
                }))
                .into_any_element(),
        );
    }

    fn show_server_menu(
        &mut self,
        id: ProjectId,
        name: String,
        server: McpServer,
        secrets: Vec<String>,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut lines = vec![];
        for secret in secrets {
            lines.push(Line::new(
                format!("Set {secret}…"),
                move |shell, window, cx| shell.set_secret(id, secret.clone(), window, cx),
            ));
        }
        let own = name.clone();
        lines.push(Line::new("Add a secret…", move |shell, window, cx| {
            let (name, server) = (own.clone(), server.clone());
            let title = match &server {
                McpServer::Command { .. } => "Which environment variable? Such as LINEAR_API_KEY.",
                McpServer::Http { .. } => "Which header? Such as Authorization.",
            };
            shell.ask_for(
                title,
                "",
                "Continue",
                move |shell, secret, window, cx| {
                    let mut server = server.clone();
                    let secret = match &mut server {
                        McpServer::Command { secrets, .. } => {
                            secrets.push(secret.clone());
                            secret
                        }
                        McpServer::Http { secrets, .. } => {
                            let held = format!("{name} {secret}");
                            secrets.insert(secret, held.clone());
                            held
                        }
                    };
                    shell.change(
                        Op::ProjectServer {
                            id,
                            name: name.clone(),
                            server: Some(server),
                        },
                        cx,
                    );
                    shell.set_secret(id, secret, window, cx);
                },
                window,
                cx,
            );
        }));
        lines.push(Line {
            danger: true,
            ..Line::new("Remove", move |shell, _, cx| {
                shell.change(
                    Op::ProjectServer {
                        id,
                        name: name.clone(),
                        server: None,
                    },
                    cx,
                );
            })
        });
        self.show_menu(at, lines, window, cx);
    }

    /// Kept by the gateway, and never read back.
    fn set_secret(
        &mut self,
        project: ProjectId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = format!(
            "What's {name}? Your gateway keeps it, for every computer that runs this project."
        );
        self.ask_for(
            title,
            "",
            "Save it",
            move |shell, value, window, cx| {
                let Some(link) = shell.link(cx) else { return };
                let asked = link.set_secret(project, name.clone(), value);
                shell.ask(asked, window, cx, |shell, (), _, cx| {
                    shell.toast("Saved", None, cx)
                });
            },
            window,
            cx,
        );
        // Typed like a password.
        if let Some(crate::over::Over::Dialog(dialog)) = &self.over
            && let Some(field) = &dialog.field
        {
            field.update(cx, |field, cx| field.set_masked(true, window, cx));
        }
    }

    fn render_devices(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let gateway = hub.link.as_ref().map(|link| link.paired().gateway);
        let now = meh_client::now_ms();
        let mut content = vec![heading("Devices").into_any_element()];
        let mut devices: Vec<_> = hub.index.state.devices.iter().collect();
        devices
            .sort_by_key(|(_, device)| (device.gateway.is_none(), device.kind == DeviceKind::App));
        for (at, (&id, device)) in devices.into_iter().enumerate() {
            let info = hub.index.workers.get(&id);
            let mut about = vec![match (
                device.kind,
                Some(id) == gateway || device.gateway.is_some(),
                id == hub.device,
            ) {
                (_, true, _) => "Gateway: your apps and other computers connect here.".to_owned(),
                (_, _, true) => "This app.".into(),
                (DeviceKind::App, ..) => "App.".into(),
                _ => "Computer.".into(),
            }];
            let mut state = String::new();
            let (mut busy, mut gone) = (false, false);
            if let Some(info) = info {
                let place = device
                    .gateway
                    .as_ref()
                    .and_then(|gateway| gateway.addresses.first());
                let place = place
                    .map(|address| address.trim_end_matches(":7433").to_owned())
                    .unwrap_or_default();
                if !place.is_empty() {
                    about.push(format!("{place}."));
                }
                // The only way it can be running there (WR8).
                if info.tags.contains("windows") {
                    about.push("In WSL on a Windows PC.".into());
                }
                if device.reserved {
                    let tags = if device.tags.is_empty() {
                        &info.tags
                    } else {
                        &device.tags
                    };
                    let tags = tags
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(" or ");
                    about.push(format!("Reserved: runs only profiles limited to {tags}."));
                }
                let names: Vec<_> = info
                    .projects
                    .iter()
                    .map(|project| meh_client::project_name(&hub.index, *project))
                    .collect();
                if !names.is_empty() {
                    about.push(format!("Runs {}.", list(&names)));
                }
                if info.disk_bytes > 0 {
                    about.push(format!("Threads use {}.", words::bytes(info.disk_bytes)));
                }
                let running = hub
                    .index
                    .threads
                    .values()
                    .filter(|t| t.worker == id && t.summary.running)
                    .count();
                (busy, gone) = (info.online && running > 0, !info.online);
                state = if !info.online {
                    match info.gone_ms {
                        Some(ms) => format!("Offline since {}", words::when(ms, now)),
                        None => "Offline".into(),
                    }
                } else if running > 0 {
                    format!("{running} running")
                } else {
                    "Connected".into()
                };
            }
            let problems = info.map(|info| info.problems.clone()).unwrap_or_default();
            let tags = info
                .map(|info| self.render_tags(at, id, &device.name, &info.tags, &device.tags, cx));
            content.push(
                row(cx)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(gone, |name| name.text_color(look.faint))
                                    .child(device.name.clone()),
                            )
                            .child(ui::quiet(about.join(" "), cx).line_height(relative(1.45)))
                            .children(tags)
                            .children(problems.into_iter().map(|problem| {
                                div()
                                    .flex()
                                    .gap(px(6.))
                                    .text_size(px(13.))
                                    .child(
                                        ui::icon("x")
                                            .size(px(13.))
                                            .mt(px(2.))
                                            .text_color(look.failed),
                                    )
                                    .child(problem)
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(7.))
                            .text_size(px(13.))
                            .text_color(look.quiet)
                            .when(busy, |state| {
                                state.child(ui::mark(Mark::Running, ("busy", at), &look))
                            })
                            .child(state),
                    )
                    .child(
                        ui::more(("device", at), &self.spots, &self.holes, cx)
                            .bg(look.raise)
                            .on_click(cx.listener(move |shell, _, window, cx| {
                                let at = shell.spots.menu(("device", at));
                                shell.show_device_menu(id, at, window, cx)
                            })),
                    )
                    .into_any_element(),
            );
        }
        let tunnels = hub.prefs.tunnels.clone();
        content.extend(offer(
            "Add a computer",
            "It runs agents, and joins with one command.",
            ui::button("new-computer", "Show the command", Weight::Plain, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.add_computer(window, cx))),
            cx,
        ));
        content.extend(offer(
            "Add another app",
            "meh on another desktop, with the same threads.",
            ui::button("new-app", "Show a link", Weight::Plain, cx).on_click(cx.listener(
                |shell, _, window, cx| {
                    let Some(link) = shell.link(cx) else { return };
                    shell.ask(link.new_code(), window, cx, |shell, code, _, cx| {
                        let known = shell
                            .hub
                            .read(cx)
                            .index
                            .state
                            .devices
                            .keys()
                            .copied()
                            .collect();
                        shell.fields.code = Some((code, known));
                    });
                },
            )),
            cx,
        ));
        if let Some((code, _)) = &self.fields.code {
            let address = code.addresses.first().map_or("", String::as_str);
            content.push(text("In meh there, choose “I already have a gateway” and paste this. It works once, for 10 minutes.", cx).into_any_element());
            content.push(self.command_box(client::invitation(address, &code.code), cx));
        }
        if !tunnels.is_empty() {
            content.push(section("Connected through SSH", cx));
            content.push(
                text(
                    "This app carries these computers' links while this one is awake.",
                    cx,
                )
                .into_any_element(),
            );
            for (at, host) in tunnels.into_iter().enumerate() {
                let stop = host.clone();
                content.push(line(
                    host,
                    "",
                    ui::button(("tunnel", at), "Stop", Weight::Plain, cx).on_click(cx.listener(
                        move |shell, _, _, cx| {
                            shell.hub.update(cx, |hub, cx| {
                                hub.remember(cx, |prefs| {
                                    prefs.tunnels.retain(|host| *host != stop)
                                });
                                hub.keep_tunnels();
                            });
                        },
                    )),
                    cx,
                ));
            }
        }
        let asking = self.fields.report.is_some();
        let label = if asking {
            "Asking your computers"
        } else {
            "Copy debug report"
        };
        content.extend(offer(
            "If something's wrong",
            "A debug report has what meh finds on each computer, and the latest from its log. Secrets are taken out.",
            ui::button("debug-report", label, Weight::Plain, cx).when(!asking, |button| {
                button.on_click(cx.listener(Self::copy_debug_report))
            }),
            cx,
        ));
        content
    }

    /// From every computer that's online, onto the clipboard (ON9).
    fn copy_debug_report(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let index = &self.hub.read(cx).index;
        let name = |id: &DeviceId| {
            index
                .state
                .devices
                .get(id)
                .map(|device| device.name.clone())
        };
        let computers = index.workers.iter().map(|(id, info)| {
            (
                *id,
                name(id).unwrap_or_else(|| "A computer".into()),
                info.online,
            )
        });
        let (online, offline): (Vec<_>, Vec<_>) = computers.partition(|(.., online)| *online);
        let mut parts = vec![format!(
            "meh app {} on {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS
        )];
        parts.extend(
            offline
                .into_iter()
                .map(|(_, name, _)| format!("== {name}\nOffline")),
        );
        if online.is_empty() {
            return self.toast("None of your computers is online.", None, cx);
        }
        self.fields.report = Some((parts, online.len()));
        for (worker, name, _) in online {
            let asked = link.ask_worker::<String>(worker, WorkerCommand::DebugReport);
            self.ask_either(asked, window, cx, move |shell, report, _, cx| {
                let Some((parts, waiting)) = &mut shell.fields.report else {
                    return;
                };
                let report = report.unwrap_or_else(|why| format!("No report: {why}"));
                parts.push(format!("== {name}\n{report}"));
                *waiting -= 1;
                if *waiting == 0 {
                    let text = parts.join("\n\n");
                    shell.fields.report = None;
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    shell.toast("Copied the debug report", None, cx);
                }
            });
        }
        cx.notify();
    }

    /// A code works once, so it goes when somebody has used it.
    pub fn app_joined(&mut self, cx: &mut Context<Self>) {
        let Some((_, known)) = &self.fields.code else {
            return;
        };
        let mut devices = self.hub.read(cx).index.state.devices.iter();
        let Some((_, device)) =
            devices.find(|(id, device)| device.kind == DeviceKind::App && !known.contains(id))
        else {
            return;
        };
        let text = format!("The app on {} joined", device.name);
        self.fields.code = None;
        self.toast(text, None, cx);
    }

    /// Its own, then yours, which can go again (WR2).
    fn render_tags(
        &self,
        at: usize,
        id: DeviceId,
        name: &str,
        automatic: &BTreeSet<String>,
        yours: &BTreeSet<String>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let own = yours.difference(automatic).enumerate().map(|(n, word)| {
            let tag = word.clone();
            ui::tag(word.clone(), true, cx).pr(px(3.)).child(
                div()
                    .id(("remove-tag", at * 1000 + n))
                    .role(Role::Button)
                    .named(format!("Remove {word} from {name}"))
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(15.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|style| style.bg(look(cx).raise_2))
                    .ring(look(cx).focus)
                    .child(ui::icon("x").size(px(11.)).text_color(look(cx).quiet))
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.change(
                            Op::DeviceTag {
                                id,
                                tag: tag.clone(),
                                on: false,
                            },
                            cx,
                        );
                    })),
            )
        });
        let (title, has) = (
            format!("Add a tag to {name}"),
            (automatic.clone(), name.to_owned()),
        );
        let add = ui::button(("add-tag", at), "Add a tag", Weight::Quiet, cx)
            .h(px(20.))
            .px(px(7.))
            .rounded(px(5.))
            .border_1()
            .border_dashed()
            .border_color(look(cx).line)
            .text_size(px(12.))
            .text_color(look(cx).faint)
            .on_click(cx.listener(move |shell, _, window, cx| {
                let (automatic, name) = has.clone();
                shell.ask_for(
                    title.clone(),
                    "",
                    "Add tag",
                    move |shell, typed, _, cx| match place::tag(&typed) {
                        Ok(tag) if automatic.contains(&tag) => {
                            shell.toast(format!("{name} is tagged {tag} already."), None, cx)
                        }
                        Ok(tag) => shell.change(Op::DeviceTag { id, tag, on: true }, cx),
                        Err(why) => shell.toast(sentence(&why), None, cx),
                    },
                    window,
                    cx,
                );
            }));
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .pt(px(4.))
            .children(
                automatic
                    .iter()
                    .map(|word| ui::tag(word.clone(), false, cx)),
            )
            .children(own)
            .child(add)
            .into_any_element()
    }

    /// WR10. Says so if nothing could run there any more.
    fn reserve(&mut self, id: DeviceId, reserved: bool, cx: &mut Context<Self>) {
        let index = &self.hub.read(cx).index;
        let Some(name) = index
            .state
            .devices
            .get(&id)
            .map(|device| device.name.clone())
        else {
            return;
        };
        let tags = place::tags(index, id);
        let fits = index
            .state
            .profiles
            .values()
            .any(|p| p.runs_on.as_ref().is_some_and(|tag| tags.contains(tag)));
        let words = match (reserved, fits) {
            (false, _) => format!("{name} runs any profile again."),
            (true, true) => format!("{name} now runs only profiles limited to one of its tags."),
            (true, false) => format!(
                "{name} is reserved, but no profile is limited to one of its tags yet. Do that in Settings, under Profiles."
            ),
        };
        self.change(Op::DeviceReserved { id, reserved }, cx);
        self.toast(words, None, cx);
    }

    fn move_gateway(
        &mut self,
        to: DeviceId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        self.toast(format!("Moving your gateway to {name}…"), None, cx);
        let asked = link.move_gateway(to, name);
        self.ask_either(asked, window, cx, |shell, moved, _, cx| {
            // The hub hears when it worked.
            if let Err(error) = moved {
                shell.toast(sentence(&error), None, cx);
            }
        });
    }

    fn show_device_menu(
        &mut self,
        id: DeviceId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.read(cx);
        let Some(device) = hub.index.state.devices.get(&id) else {
            return;
        };
        let (rename, name) = (device.name.clone(), device.name.clone());
        let is_gateway = hub
            .link
            .as_ref()
            .is_some_and(|link| link.paired().gateway == id);
        let own = id == hub.device;
        let mut lines = vec![Line::new("Rename", move |shell, window, cx| {
            shell.ask_for(
                "Rename this device",
                &rename,
                "Rename",
                move |shell, name, _, cx| {
                    shell.change(Op::DeviceName { id, name }, cx);
                },
                window,
                cx,
            );
        })];
        if hub.index.workers.contains_key(&id) {
            let reserved = device.reserved;
            let words = if reserved {
                "Stop reserving it"
            } else {
                "Reserve for its tags"
            };
            lines.push(Line::new(words, move |shell, _, cx| {
                shell.reserve(id, !reserved, cx)
            }));
        }
        let info = hub.index.workers.get(&id);
        if !is_gateway && info.is_some_and(|info| info.online) {
            let (name, now) = (name.clone(), hub.gateway_name());
            lines.push(Line::new("Make it the gateway…", move |shell, window, cx| {
                let making = name.clone();
                shell.confirm(
                    format!("Make {name} your gateway?"),
                    format!(
                        "Your apps and other computers connect to {name} instead of {now}, so it has to stay on. What {now} keeps for them moves there: settings, API keys, sign-ins and secrets. Threads stay where they are."
                    ),
                    "Make it the gateway",
                    then(move |shell, window, cx| {
                        shell.move_gateway(id, making.clone(), window, cx)
                    }),
                    window,
                    cx,
                );
            }));
        }
        // Everything goes through it, so it can't be cut off from here.
        if !is_gateway {
            let what = if own {
                "This app forgets your threads and has to be set up again. The threads carry on."
                    .to_owned()
            } else if device.kind == DeviceKind::App {
                "It's cut off right away. You can add it again later.".to_owned()
            } else {
                "It's cut off right away. Its threads stay on it, and you can add it again later."
                    .to_owned()
            };
            lines.push(Line {
                danger: true,
                ..Line::new("Remove…", move |shell, window, cx| {
                    shell.confirm(
                        format!("Remove {name}?"),
                        what.clone(),
                        "Remove device",
                        then(move |shell, _, cx| {
                            shell.change(Op::DeviceGone { id }, cx);
                        }),
                        window,
                        cx,
                    );
                })
            });
        }
        self.show_menu(at, lines, window, cx);
    }

    fn ask_github(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let workers = self.hub.read(cx).index.workers.iter();
        for worker in workers
            .filter(|(_, info)| info.online)
            .map(|(id, _)| *id)
            .collect::<Vec<_>>()
        {
            self.ask_who_on_github(&link, worker, window, cx);
        }
    }

    /// Nothing uses it any more. It comes back with the next profile for it.
    fn remove_agent(&mut self, harness: Harness, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        self.hub.update(cx, |hub, cx| {
            for (worker, info) in &hub.index.workers {
                // A mehd from before agents could be removed doesn't say what's coming.
                let can = info.online && info.installing.is_some();
                if can && compose::presence(info, harness) != Presence::Absent {
                    let off = WorkerCommand::UseAgent { harness, on: false };
                    hub.report(link.ask_worker::<()>(*worker, off), cx);
                }
            }
        });
    }

    pub fn ask_who_on_github(
        &mut self,
        link: &meh_client::link::Link,
        worker: DeviceId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked = link.ask_worker::<String>(worker, WorkerCommand::WhoOnGitHub);
        self.ask_either(asked, window, cx, move |shell, who, _, _| {
            drop(shell.fields.github.insert(worker, who))
        });
    }

    fn render_github_page(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hub = self.hub.read(cx);
        let mut content = vec![
            heading("GitHub").into_any_element(),
            text("Each computer uses its own sign-in, through GitHub's gh command, to clone, push and watch pull requests.", cx).into_any_element(),
        ];
        for (at, (&worker, info)) in hub.index.workers.iter().enumerate() {
            let known = self.fields.github.get(&worker);
            let words = match known {
                _ if !info.online => "Offline".into(),
                None => "Asking".into(),
                Some(Ok(who)) => format!("Signed in as {who}"),
                Some(Err(why)) => why.clone(),
            };
            let needs = info.online && matches!(known, Some(Err(_)));
            let button =
                ui::button(
                    ("github", at),
                    if needs { "Sign in" } else { "Sign in again" },
                    Weight::Plain,
                    cx,
                )
                .when(!info.online, |button| button.invisible())
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.sign_in_to_github(worker, window, cx)
                }));
            content.push(line(hub.device_name(worker), words, button, cx));
        }
        content
    }
}

/// "npx -y linear-mcp" or "https://mcp.linear.app/mcp", and a name for it.
fn read_server(typed: &str) -> Option<(String, McpServer)> {
    let typed = typed.trim();
    if typed.starts_with("https://") || typed.starts_with("http://") {
        let host = typed
            .split("//")
            .nth(1)?
            .split(['/', ':', '?'])
            .next()
            .filter(|host| !host.is_empty())?;
        // "mcp.linear.app" is Linear's.
        let parts: Vec<_> = host
            .split('.')
            .filter(|part| !["mcp", "www", "api"].contains(part))
            .collect();
        let bare = host.parse::<std::net::Ipv4Addr>().is_ok() || host.starts_with('[');
        let name = if bare {
            "server"
        } else {
            parts.first().unwrap_or(&host)
        }
        .to_owned();
        return Some((
            name,
            McpServer::Http {
                url: typed.into(),
                secrets: BTreeMap::new(),
                sign_in: false,
            },
        ));
    }
    let words = split_words(typed)?;
    let (command, args) = words.split_first()?;
    // The package says more than "npx" does.
    let program = command.rsplit(['/', '\\']).next()?.trim_end_matches(".exe");
    let runner = [
        "npx", "uvx", "node", "python", "python3", "bun", "bunx", "deno", "docker",
    ]
    .contains(&program);
    let named = args
        .iter()
        .rfind(|arg| !arg.starts_with('-'))
        .filter(|_| runner)
        .map_or(program, String::as_str);
    let mut parts = named.rsplit('/');
    let last = parts.next()?.split('@').next()?;
    let last = [".js", ".mjs", ".cjs", ".ts", ".py"]
        .iter()
        .find_map(|end| last.strip_suffix(end))
        .unwrap_or(last);
    // "@sentry/mcp-server" is Sentry's.
    let scope = parts.next().and_then(|scope| scope.strip_prefix('@'));
    let plain = ["mcp", "mcp-server", "server-mcp", "server"].contains(&last);
    let name = scope.filter(|_| plain).unwrap_or(last);
    let name = if name.is_empty() { program } else { name };
    Some((
        name.to_owned(),
        McpServer::Command {
            command: command.clone(),
            args: args.to_vec(),
            secrets: vec![],
        },
    ))
}

/// Like a shell would, with quotes. None if one is left open.
fn split_words(text: &str) -> Option<Vec<String>> {
    let (mut words, mut word, mut quote, mut any) = (vec![], String::new(), None, false);
    for c in text.chars() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => (quote, any) = (Some(c), true),
            (None, c) if c.is_whitespace() => {
                if any || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            (None, c) => word.push(c),
        }
    }
    if any || !word.is_empty() {
        words.push(word);
    }
    quote.is_none().then_some(words)
}

/// "a", "a and b", "a, b and c".
fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}

fn after(ms: Option<u64>) -> String {
    match ms {
        None => "Never".into(),
        Some(ms) if ms < DAY => format!("After {}", words::count(ms / HOUR, "hour")),
        Some(ms) => format!("After {}", words::count(ms / DAY, "day")),
    }
}

fn section(name: &'static str, cx: &App) -> AnyElement {
    div()
        .pt(px(14.))
        .text_size(px(15.))
        .font_weight(FontWeight::BOLD)
        .text_color(look(cx).text)
        .child(name)
        .into_any_element()
}

/// What it is, its control beside it, and what that means under it.
fn setting(
    name: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let detail = detail.into();
    div()
        .flex()
        .flex_wrap()
        .items_start()
        .gap_x(px(12.))
        .gap_y(px(4.))
        .child(
            div()
                .w(px(150.))
                .flex_none()
                .min_h(px(28.))
                .flex()
                .items_center()
                .text_color(look(cx).quiet)
                .child(name.into()),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(220.))
                .min_h(px(28.))
                .flex()
                .flex_col()
                .items_start()
                .justify_center()
                .gap(px(4.))
                .child(control)
                .when(!detail.is_empty(), |words| {
                    words.child(ui::quiet(detail, cx).text_color(look(cx).faint))
                }),
        )
        .into_any_element()
}

/// Something you can do here, under a heading of its own.
fn offer(
    name: &'static str,
    detail: &'static str,
    button: impl IntoElement,
    cx: &App,
) -> [AnyElement; 3] {
    [
        section(name, cx),
        text(detail, cx).mt(px(-8.)).into_any_element(),
        div().flex().child(button).into_any_element(),
    ]
}

/// One of a list: a computer, say, what's known about it, and a button.
fn line(
    name: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    button: impl IntoElement,
    cx: &App,
) -> AnyElement {
    let detail = detail.into();
    row(cx)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(name.into()))
                .when(!detail.is_empty(), |words| {
                    words.child(ui::quiet(detail, cx))
                }),
        )
        .child(button)
        .into_any_element()
}

fn row(_: &App) -> Div {
    div().flex().items_center().gap(px(12.)).py(px(7.))
}

fn add(id: &'static str, words: &'static str, cx: &App) -> Stateful<Div> {
    ui::button(id, words, Weight::Plain, cx)
        .self_start()
        .flex_row_reverse()
        .child(ui::icon("plus").size(px(13.)).text_color(look(cx).quiet))
}

#[cfg(test)]
mod tests {
    use super::*;
    // GPUI has one of its own.
    use std::prelude::v1::test;

    #[test]
    fn servers_are_named_for_what_they_are() {
        let name = |typed: &str| read_server(typed).map(|(name, _)| name);
        assert_eq!(
            name("https://mcp.linear.app/mcp").as_deref(),
            Some("linear")
        );
        assert_eq!(
            name("http://127.0.0.1:47831/mcp").as_deref(),
            Some("server")
        );
        assert_eq!(
            name("http://localhost:3000/mcp").as_deref(),
            Some("localhost")
        );
        assert_eq!(
            name("npx -y @sentry/mcp-server@latest").as_deref(),
            Some("sentry")
        );
        assert_eq!(name("npx -y @acme/tickets").as_deref(), Some("tickets"));
        assert_eq!(
            name("/usr/bin/node /srv/board.mjs").as_deref(),
            Some("board")
        );
        assert_eq!(name("bench-tools --port 1").as_deref(), Some("bench-tools"));
        assert_eq!(name("node tools/bench.js").as_deref(), Some("bench"));
        assert_eq!(name("   "), None);
        assert_eq!(name("sh -c 'left open"), None);
        let (_, server) = read_server(r#"sh -c "a b" """#).unwrap();
        assert!(matches!(server, McpServer::Command { args, .. } if args == ["-c", "a b", ""]));
    }
}
