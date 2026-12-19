use crate::{
    groups::Grouped,
    look::look,
    over::{Answer, Line, Wait, then},
    rows::{Head, Row, group, section},
    settings::search::Search,
    shell::{At, Shell},
    ui::{self, Weight, mono},
};
use gpui_kit::*;
use meh_client::{sidebar::Page, words};
use meh_link::{
    api::{
        projects::{RemoveProject, RemoveProjectServer, SetProjectServer},
        settings::{Change, Named},
    },
    shared::{McpServer, Project, Setup},
};
use meh_proto::{id::ProjectId, pr::github_repository};
use std::collections::BTreeMap;

impl Shell {
    pub fn render_projects(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let add = ui::button("add-project-here", "Add project", Weight::Main, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_project(window, cx)));
        let state = &self.hub.read(cx).index.state;
        let projects = state.real_projects();
        let mut projects: Vec<_> = projects.map(|(id, its)| (*id, its.clone())).collect();
        projects.sort_by_key(|(_, project)| project.name.to_lowercase());
        let search = self.search_page(Page::Projects, projects.len(), window, cx);
        projects.retain(|(_, project)| {
            let also = [project.remote.as_deref(), project.group.as_deref()];
            search.finds(&project.name, &also)
        });
        let rows = projects.into_iter().enumerate().map(|(at, (id, project))| {
            let from = self.where_from(id, &project, cx);
            let row = Row::new(project.name.clone()).icon("folder", cx);
            let row = match project.remote.as_deref().map(github_repository) {
                Some(Some(repository)) => row.detail(repository),
                Some(None) => row.code(from),
                None => row.detail(from),
            };
            row.show_some(project.group.map(|group| ui::tag(group, true, cx)))
                .opens(
                    ("project", at),
                    cx.listener(move |shell, _, window, cx| shell.go(At::Project(id), window, cx)),
                )
                .render(cx)
        });
        let rows: Vec<_> = rows.collect();
        let list = if rows.is_empty() && search.is_on() {
            Search::nothing(cx)
        } else if rows.is_empty() {
            ui::quiet("A project is a git repository that agents work on.", cx)
                .text_size(px(13.))
                .into_any_element()
        } else {
            group(rows)
        };
        let head = Head::new("Projects").action(add).render();
        [Some(head), search.field, Some(list)]
            .into_iter()
            .flatten()
            .collect()
    }

    fn where_from(&self, id: ProjectId, project: &Project, cx: &App) -> String {
        if let Some(remote) = &project.remote {
            return remote.clone();
        }
        let hub = self.hub.read(cx);
        let workers = hub.index.workers.iter();
        let on = workers.filter(|(_, info)| info.projects.has.contains(&id));
        let on: Vec<_> = on.map(|(worker, _)| hub.device_name(*worker)).collect();
        if on.is_empty() {
            "No remote".into()
        } else {
            format!("Only on {}, because it has no remote", words::all(&on))
        }
    }

    pub fn render_project(
        &mut self,
        id: ProjectId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(project) = self.hub.read(cx).index.state.projects.get(&id).cloned() else {
            return vec![];
        };
        let from = self.where_from(id, &project, cx);
        let from = if project.remote.is_some() {
            mono(from).text_color(look(cx).quiet).into_any_element()
        } else {
            ui::quiet(from, cx).text_size(px(13.)).into_any_element()
        };
        let more = ui::more("project", &self.spots, &self.holes, cx)
            .bg(look(cx).raise_2)
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("project");
                shell.show_project_menu(id, at, window, cx)
            }));
        let head = Head::new(project.name)
            .below(self.at, &cx.weak_entity(), cx)
            .about(from)
            .action(more);
        let mut content = vec![
            head.render(),
            group([self.group_row(Grouped::Project(id), cx)]),
            self.render_worktrees(id, &project.setup, window, cx),
        ];
        if !project.servers.is_empty() {
            content.push(self.render_servers(id, &project.servers, cx));
        }
        content
    }

    fn show_project_menu(
        &mut self,
        id: ProjectId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(project) = self.hub.read(cx).index.state.projects.get(&id) else {
            return;
        };
        let (rename, remove) = (project.name.clone(), project.name.clone());
        let rename = Line::new("Rename", move |shell, window, cx| {
            shell.ask_for(
                "Rename this project",
                &rename,
                "Rename",
                move |shell, name, _, cx| {
                    let of = Named::Project(id);
                    shell.change(Change::Name { of, name }, cx);
                },
                window,
                cx,
            );
        });
        let remove = Line::new("Remove…", move |shell, window, cx| {
            shell.confirm_removal(
                format!("Remove {remove}?"),
                "It's gone from meh on every device. Its folders and its threads' branches stay put.",
                vec![],
                "Remove project",
                then(move |shell, window, cx| {
                    shell.change(RemoveProject { project: id }, cx);
                    shell.leave_removed(Page::Projects, window, cx);
                }),
                window,
                cx,
            );
        });
        let remove = Line {
            danger: true,
            ..remove
        };
        self.show_menu(at, vec![rename, remove], window, cx);
    }

    fn render_worktrees(
        &mut self,
        id: ProjectId,
        setup: &Setup,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let set = move |change: fn(&mut Setup, String)| {
            move |shell: &mut Self, value: String, cx: &mut Context<Self>| {
                let projects = &shell.hub.read(cx).index.state.projects;
                let setup = projects.get(&id).map(|project| project.setup.clone());
                let mut setup = setup.unwrap_or_default();
                change(&mut setup, value);
                shell.change(Change::ProjectSetup { project: id, setup }, cx);
            }
        };
        let copy = self.saved_field(
            "copy",
            &setup.copy.join(", "),
            ".env, target/",
            set(|setup, text| {
                let parts = text.split(',').map(|part| part.trim().to_owned());
                setup.copy = parts.filter(|part| !part.is_empty()).collect();
            }),
            window,
            cx,
        );
        let script = self.saved_field(
            "script",
            setup.script.as_deref().unwrap_or(""),
            "scripts/setup.sh",
            set(|setup, text| setup.script = (!text.is_empty()).then_some(text)),
            window,
            cx,
        );
        let cleanup = self.saved_field(
            "cleanup",
            setup.cleanup.as_deref().unwrap_or(""),
            "docker compose down",
            set(|setup, text| setup.cleanup = (!text.is_empty()).then_some(text)),
            window,
            cx,
        );
        let copied = "Files that aren't in git, separated by commas";
        let rows = [
            ("Copy from your checkout", copied, "copy", copy),
            ("Setup script", "Before the agent starts", "script", script),
            (
                "Cleanup script",
                "Before the worktree is deleted",
                "cleanup",
                cleanup,
            ),
        ]
        .map(|(name, detail, key, input)| {
            let row = Row::new(name).detail(detail);
            self.field_row(row, Some(key), input, true, window, cx)
                .render(cx)
        });
        section("Worktrees", rows)
    }

    fn render_servers(
        &self,
        id: ProjectId,
        servers: &BTreeMap<String, McpServer>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rows: Vec<_> = servers
            .iter()
            .enumerate()
            .map(|(at, (name, server))| {
                let what = match server {
                    McpServer::Command { command, args, .. } => {
                        [std::slice::from_ref(command), args].concat().join(" ")
                    }
                    McpServer::Http { url, .. } => url.clone(),
                };
                let (own, server) = (name.clone(), server.clone());
                let more = ui::more(("server", at), &self.spots, &self.holes, cx).on_click(
                    cx.listener(move |shell, _, window, cx| {
                        shell.show_server_menu(
                            id,
                            own.clone(),
                            server.clone(),
                            shell.spots.menu(("server", at)),
                            window,
                            cx,
                        );
                    }),
                );
                Row::new(name.clone())
                    .icon("plug", cx)
                    .code(what)
                    .control(more)
                    .render(cx)
            })
            .collect();
        section("Only for this project", rows)
    }

    fn show_server_menu(
        &mut self,
        id: ProjectId,
        name: String,
        server: McpServer,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let secrets: Vec<String> = match &server {
            McpServer::Command { secrets, .. } => secrets.clone(),
            McpServer::Http { secrets, .. } => secrets.values().cloned().collect(),
        };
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
                McpServer::Command { .. } => {
                    "Which environment variable? Something like LINEAR_API_KEY."
                }
                McpServer::Http { .. } => "Which header? Something like Authorization.",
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
                        SetProjectServer {
                            project: id,
                            name: name.clone(),
                            server,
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
            ..Line::new("Remove…", move |shell, window, cx| {
                let gone = RemoveProjectServer {
                    project: id,
                    name: name.clone(),
                };
                shell.confirm_removal(
                    format!("Remove {name}?"),
                    "Agents lose its tools in this project.",
                    vec![],
                    "Remove connector",
                    then(move |shell, _, cx| shell.change(gone.clone(), cx)),
                    window,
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
            "What's {name}? Your gateway keeps it for every device that runs this project."
        );
        self.ask_for_secret(
            title,
            move |shell, value, _, cx| {
                let Some(link) = shell.link(cx) else {
                    return Answer::Done;
                };
                Answer::Waits(Wait {
                    on: link.set_secret(project, name.clone(), value),
                    to: format!("save {name}"),
                    then: then(|_, _, _| {}),
                })
            },
            window,
            cx,
        );
    }
}
