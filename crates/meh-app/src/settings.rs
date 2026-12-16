use crate::{
    groups::Grouped,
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
    sidebar::Page,
    words::{self, Room},
};
use meh_link::{
    api::{NewCode, NewVersion, UsageReport, WorkerCommand},
    client,
    pairing::DeviceKind,
    place,
    shared::{McpServer, Op, Setup},
};
use meh_proto::{
    id::{DeviceId, ProfileId, ProjectId},
    profile::{Account, Harness},
    thread::Mark,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

#[derive(Default)]
pub struct Fields {
    held: BTreeMap<String, Held>,
    pub diagnostics: crate::general::UnsharedDiagnostics,
    pub licenses: Option<Entity<crate::licenses::LicenseList>>,
    pub connectors: crate::connectors::State,
    pub usage: Option<Vec<UsageReport>>,
    pub report: Option<(Vec<String>, usize)>,
    pub usage_waiting: usize,
    pub github: BTreeMap<DeviceId, Result<String, String>>,
    code: Option<(NewCode, BTreeSet<DeviceId>)>,
}

struct Held {
    field: Entity<InputState>,
    last_saved: Rc<RefCell<String>>,
    last_shared: String,
}

type Save = Rc<dyn Fn(&mut Shell, String, &mut Context<Shell>)>;

impl Shell {
    pub fn arrive_at_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.at {
            At::Usage => self.ask_usage(window, cx),
            At::Settings(Page::GitHub) => self.ask_github(window, cx),
            At::Settings(Page::Connectors) => self.arrive_at_connectors(window, cx),
            At::Licenses => {
                let list = cx.new(|cx| crate::licenses::LicenseList::new(window, cx));
                self.fields.licenses = Some(list);
            }
            _ => {}
        }
    }

    pub fn change(&self, op: Op, cx: &mut Context<Self>) {
        self.hub.update(cx, |hub, cx| hub.change(vec![op], cx));
    }

    pub fn saved_field(
        &mut self,
        key: &str,
        value: &str,
        placeholder: &'static str,
        save: impl Fn(&mut Self, String, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Input {
        if let Some(held) = self.fields.held.get_mut(key) {
            if held.last_shared != value {
                held.last_shared = value.to_owned();
                let mut last_saved = held.last_saved.borrow_mut();
                if held.field.read(cx).value().trim() == *last_saved && *last_saved != value {
                    value.clone_into(&mut last_saved);
                    let value = value.to_owned();
                    held.field
                        .update(cx, |field, cx| field.set_value(value, window, cx));
                }
            }
            return Input::new(&held.field);
        }
        let value = value.to_owned();
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .default_value(value.clone())
        });
        let save: Save = Rc::new(save);
        let last_saved = Rc::new(RefCell::new(value.clone()));
        let last = last_saved.clone();
        cx.subscribe_in(&field, window, move |shell, field, event, _, cx| {
            if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                let now = field.read(cx).value().trim().to_owned();
                if now != *last.borrow() {
                    last.borrow_mut().clone_from(&now);
                    save(shell, now, cx);
                }
            }
        })
        .detach();
        let input = Input::new(&field);
        self.fields.held.insert(
            key.to_owned(),
            Held {
                field,
                last_saved,
                last_shared: value,
            },
        );
        input
    }

    pub fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let at = self.at;
        let tabs = Page::ALL.map(|page| {
            ui::choice(page.name(), page.name(), at.page() == Some(page), cx).on_click(
                cx.listener(move |shell, _, window, cx| shell.go(At::Settings(page), window, cx)),
            )
        });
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
            At::Settings(Page::General) => self.render_general(window, cx),
            At::Credits => self.render_credits(cx),
            At::Settings(Page::Profiles) => self.render_profiles(cx),
            At::Settings(Page::Projects) => self.render_projects(cx),
            At::Settings(Page::Connectors) => self.render_connectors(cx),
            At::Settings(Page::Devices) => self.render_devices(cx),
            At::Settings(Page::GitHub) => self.render_github_page(cx),
            At::Project(project) => self.render_project(project, window, cx),
            _ => vec![],
        });
        page(format!("{at:?}"), content)
    }

    fn render_profiles(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look(cx);
        let hub = self.hub.read(cx);
        let now = meh_client::now_ms();
        let mut content = vec![
            heading("Profiles").into_any_element(),
            text(
                "An agent and its account. Add a ChatGPT plan or an API key once, and every device can use it. A Claude subscription, a Google account and Agent Platform are signed in to on each device.",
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
                (_, true) if shared => "No device can use it now.".into(),
                (_, true) => "Not signed in anywhere.".into(),
                (_, false) if shared => {
                    format!("Kept by your gateway, for {}.", words::all(&places))
                }
                (_, false) => format!("Signed in on {}.", words::all(&places)),
            };
            let who = words::account(profile.harness, &profile.account);
            let group = profile.group.clone();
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
                            .child(ui::quiet(places, cx)),
                    )
                    .children(group.map(|group| ui::tag(group, true, cx).mt(px(4.))))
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
        let index = &self.hub.read(cx).index;
        let sign_outs = compose::sign_outs(index, id).into_iter();
        let sign_outs: Vec<_> = sign_outs
            .map(|(names, command)| (format!("On {names}"), command))
            .collect();
        let kept = match profile.account {
            Account::ChatGpt { .. } => "Your gateway signs out of ChatGPT.",
            Account::ApiKey { .. } => "Your gateway deletes its copy of the key.",
            Account::AgentPlatform { .. } => "Google Cloud stays signed in on your devices.",
            Account::Subscription { .. } if sign_outs.is_empty() => {
                "The account stays signed in on your devices."
            }
            Account::Subscription { .. } => {
                "You stay signed in on your devices. To sign out there too, run this first:"
            }
        };
        let harness = profile.harness;
        let mut all = index.state.profiles.iter();
        let is_last = !all.any(|(other, its)| *other != id && its.harness == harness);
        let agent = if is_last && compose::has_mehs_copy(index, harness) {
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
                shell.confirm_with(
                    format!("Remove {remove}?"),
                    format!("Threads that use it can't take new turns.{agent} {kept}"),
                    sign_outs.clone(),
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
        lines.push(Line::default());
        lines.push(Line::heading("Group"));
        lines.extend(self.group_lines_of(Grouped::Profile(id), cx));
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
        format!("Checked out on {}.", words::all(&places))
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

        let it = Grouped::Project(id);
        let words = project.group.clone().unwrap_or_else(|| "None".into());
        let group = ui::select("project-group", None, words, &self.spots, cx).on_click(
            cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.under("project-group");
                shell.show_group_menu(it, at, window, cx);
            }),
        );
        content.push(setting(
            "Group",
            "It uses that group's profiles, connectors and devices, and any in no group.",
            group,
            cx,
        ));

        self.render_worktrees(id, &project.setup, &mut content, window, cx);
        if !project.servers.is_empty() {
            self.render_servers(id, &project.servers, &mut content, cx);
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

    fn render_servers(
        &self,
        id: ProjectId,
        servers: &BTreeMap<String, McpServer>,
        content: &mut Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) {
        let look = look(cx);
        content.push(section("Only for this project", cx));
        content.push(text("MCP servers that no other project needs. Your gateway keeps their secrets, so you set each one once.", cx).into_any_element());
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

    fn set_secret(
        &mut self,
        project: ProjectId,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = format!(
            "What's {name}? Your gateway keeps it, for every device that runs this project."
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
            let is_gateway = Some(id) == gateway || device.gateway.is_some();
            let about = match (device.kind, is_gateway, id == hub.device) {
                (_, true, _) => "Gateway: your clients and other devices connect here.",
                (_, _, true) => "This app.",
                (DeviceKind::App, ..) => "App.",
                (DeviceKind::Phone, ..) => "Phone.",
                (DeviceKind::Script, ..) => "Script.",
                (DeviceKind::Computer, ..) => "",
            };
            let mut about: Vec<_> = Some(about.to_owned())
                .filter(|about| !about.is_empty())
                .into_iter()
                .collect();
            let mut state = String::new();
            let (mut busy, mut gone) = (false, false);
            if let Some(info) = info {
                if !info.release.is_empty() {
                    about.push(format!("meh {}.", info.release));
                }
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
                if info.tags.contains("windows") {
                    about.push("In WSL on a Windows PC.".into());
                }
                if let Some(group) = &device.group {
                    about.push(format!("Only for {group} projects."));
                }
                if device.no_threads {
                    about.push("Doesn't run threads.".into());
                }
                about.extend(compose::agents(info));
                let names: Vec<_> = info
                    .projects
                    .iter()
                    .map(|project| meh_client::project_name(&hub.index, *project))
                    .collect();
                if !names.is_empty() && !device.no_threads {
                    about.push(format!("Runs {}.", words::all(&names)));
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
            let update = info
                .and_then(|info| info.update.as_ref().map(|update| (update, info.online)))
                .map(|(update, online)| self.render_new_version(at, id, update, online, cx));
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
                            .children(update)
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
            "Add a device",
            "It runs agents, and joins with one command.",
            ui::button("new-device", "Show the command", Weight::Plain, cx)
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
                    "This app carries these devices' links while the device it's on is awake.",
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
            "Asking your devices"
        } else {
            "Copy debug report"
        };
        content.extend(offer(
            "If something's wrong",
            "A debug report has what meh finds on each device, and the latest from its log. Secrets are taken out.",
            ui::button("debug-report", label, Weight::Plain, cx).when(!asking, |button| {
                button.on_click(cx.listener(Self::copy_debug_report))
            }),
            cx,
        ));
        content
    }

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
                name(id).unwrap_or_else(|| "A device".into()),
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
            return self.toast("None of your devices is online.", None, cx);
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

    fn run_threads_on(&mut self, id: DeviceId, on: bool, cx: &mut Context<Self>) {
        let name = self.hub.read(cx).device_name(id);
        let words = if on {
            format!("{name} runs threads again.")
        } else {
            format!("{name} takes no more threads. The ones running there finish first.")
        };
        self.change(Op::DeviceThreads { id, on }, cx);
        self.toast(words, None, cx);
    }

    fn render_new_version(
        &self,
        at: usize,
        id: DeviceId,
        update: &NewVersion,
        online: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let is_automatic = !self.hub.read(cx).index.state.no_updates;
        let words = words::new_version(update, is_automatic, meh_client::now_ms());
        let button = ui::button(("update", at), "Update now", Weight::Plain, cx).on_click(
            cx.listener(move |shell, _, window, cx| shell.update_computer(id, window, cx)),
        );
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(10.))
            .gap_y(px(4.))
            .mt(px(4.))
            .text_size(px(13.))
            .child(words)
            .when(online, |line| line.child(button))
    }

    pub fn update_computer(&mut self, id: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let name = hub.device_name(id);
        let running = hub
            .index
            .threads
            .values()
            .filter(|thread| thread.worker == id && thread.summary.running);
        let running = running.count() as u64;
        if running == 0 {
            return self.start_new_version(id, window, cx);
        }
        let (verb, turns) = match running {
            1 => ("is", "its turn"),
            _ => ("are", "their turns"),
        };
        self.confirm(
            format!("Update {name} now?"),
            format!(
                "{} {verb} running there. This stops {turns}. Send a message to go on from there.",
                words::count(running, "thread")
            ),
            "Update now",
            then(move |shell, window, cx| shell.start_new_version(id, window, cx)),
            window,
            cx,
        );
    }

    fn start_new_version(&mut self, id: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let name = self.hub.read(cx).device_name(id);
        let asked = link.ask_worker::<()>(id, WorkerCommand::Update);
        self.ask(asked, window, cx, move |shell, (), _, cx| {
            shell.toast(format!("{name} is starting its new version."), None, cx);
        });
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
            let on = device.no_threads;
            let words = if on {
                "Run threads on it"
            } else {
                "Don't run threads on it"
            };
            lines.push(Line::new(words, move |shell, _, cx| {
                shell.run_threads_on(id, on, cx)
            }));
        }
        let runs_threads = hub.index.workers.contains_key(&id);
        let info = hub.index.workers.get(&id);
        if !is_gateway && info.is_some_and(|info| info.online) {
            let (name, now) = (name.clone(), hub.gateway_name());
            lines.push(Line::new("Make it the gateway…", move |shell, window, cx| {
                let making = name.clone();
                shell.confirm(
                    format!("Make {name} your gateway?"),
                    format!(
                        "Your clients and other devices connect to {name} instead of {now}, so it has to stay on. What {now} keeps for them moves there: settings, API keys, sign-ins and secrets. Threads stay where they are."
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
        if !is_gateway {
            let what = if own {
                "This app forgets your threads and has to be set up again. The threads carry on."
                    .to_owned()
            } else if device.kind == DeviceKind::App {
                "It's cut off right away. You can add it again later.".to_owned()
            } else {
                "It's cut off right away, and forgets the keys your gateway lent it. You can add it again later. Its threads stay on it, and so do its own sign-ins. To sign out there, run these on it:"
                    .to_owned()
            };
            let mut sign_outs = vec![];
            if device.kind == DeviceKind::Computer {
                sign_outs = compose::sign_outs_on(&hub.index, id);
                sign_outs.push(("GitHub".to_owned(), GITHUB_SIGN_OUT.to_owned()));
            }
            lines.push(Line {
                danger: true,
                ..Line::new("Remove…", move |shell, window, cx| {
                    shell.confirm_with(
                        format!("Remove {name}?"),
                        what.clone(),
                        sign_outs.clone(),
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
        if runs_threads {
            lines.push(Line::default());
            lines.push(Line::heading("Group"));
            lines.extend(self.group_lines_of(Grouped::Device(id), cx));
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

    fn remove_agent(&mut self, harness: Harness, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        self.hub.update(cx, |hub, cx| {
            for (worker, info) in &hub.index.workers {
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
            text("Each device uses its own sign-in, through GitHub's gh command, to clone, push and watch pull requests.", cx).into_any_element(),
        ];
        for (at, (&worker, info)) in hub.index.workers.iter().enumerate() {
            let known = self.fields.github.get(&worker);
            let words = match known {
                _ if !info.online => "Offline".into(),
                None => "Asking".into(),
                Some(Ok(who)) => format!("Signed in as {who}"),
                Some(Err(why)) if why.contains("isn't signed in") => "Not signed in".into(),
                Some(Err(why)) => meh_client::limits::capital(why),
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
        if self.fields.github.values().any(Result::is_ok) {
            content.push(text("To sign out, run this on the device:", cx).into_any_element());
            content.push(self.command_box(GITHUB_SIGN_OUT.to_owned(), cx));
        }
        content
    }
}

const GITHUB_SIGN_OUT: &str = "gh auth logout --hostname github.com";

pub fn section(name: &'static str, cx: &App) -> AnyElement {
    div()
        .pt(px(14.))
        .text_size(px(15.))
        .font_weight(FontWeight::BOLD)
        .text_color(look(cx).text)
        .child(name)
        .into_any_element()
}

pub fn setting(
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

pub fn row(_: &App) -> Div {
    div().flex().items_center().gap(px(12.)).py(px(7.))
}

pub fn add(id: &'static str, words: &'static str, cx: &App) -> Stateful<Div> {
    ui::button(id, words, Weight::Plain, cx)
        .self_start()
        .flex_row_reverse()
        .child(ui::icon("plus").size(px(13.)).text_color(look(cx).quiet))
}
