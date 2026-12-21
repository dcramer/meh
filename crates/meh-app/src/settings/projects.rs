use crate::{
    groups::Grouped,
    look::{button_ground, look},
    over::{Line, then},
    rows::{Head, Row, group, section},
    settings::search::Search,
    shell::{At, Shell},
    ui::{self, Weight, mono},
};
use gpui_kit::*;
use meh_client::{sidebar::Page, words};
use meh_link::{
    api::{
        projects::RemoveProject,
        settings::{Change, Named},
    },
    shared::{Project, Setup},
};
use meh_proto::{id::ProjectId, remote::github_repository};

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
                .text_size(ui::CONTROL)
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
        if project.is_folder {
            return if on.is_empty() {
                "Folder".into()
            } else {
                format!("Folder on {}", words::all(&on))
            };
        }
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
            ui::quiet(from, cx)
                .text_size(ui::CONTROL)
                .into_any_element()
        };
        let more = ui::more("project", &self.spots, &self.holes, cx)
            .bg(button_ground(&look(cx)))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("project");
                shell.show_project_menu(id, at, window, cx)
            }));
        let head = Head::new(project.name)
            .below(self.at, &cx.weak_entity(), cx)
            .about(from)
            .action(more);
        let mut settings = vec![self.group_row(Grouped::Project(id), cx)];
        if !project.is_folder {
            settings.push(self.habitat_row(Some(id), cx));
        }
        let mut page = vec![head.render(), group(settings)];
        if !project.is_folder {
            page.push(self.render_worktrees(id, &project.setup, window, cx));
        }
        page.push(self.render_connectors_of(id, window, cx));
        page.extend(self.render_folders_of(id, cx));
        page
    }

    fn show_project_menu(
        &mut self,
        id: ProjectId,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = &self.hub.read(cx).index.state;
        let Some(project) = state.projects.get(&id) else {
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
            let state = &shell.hub.read(cx).index.state;
            let its = state.connectors_only_for(id);
            let its = its.map(|id| state.connectors[&id].name.clone());
            let what = what_goes_with_it(its.collect());
            shell.confirm_removal(
                format!("Remove {remove}?"),
                what,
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
}

fn what_goes_with_it(mut connectors: Vec<String>) -> String {
    connectors.sort_by_key(|name| name.to_lowercase());
    let also = match connectors.len() {
        0 => String::new(),
        1 => format!(" Its connector {} goes too.", connectors[0]),
        _ => format!(" Its connectors {} go too.", words::all(&connectors)),
    };
    format!(
        "It's gone from meh on every device.{also} Its folders and its threads' branches stay put."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn removing_a_project_names_the_connectors_that_go_with_it() {
        let says = |names: &[&str]| {
            let names = names.iter().map(ToString::to_string);
            what_goes_with_it(names.collect())
        };
        assert!(!says(&[]).contains("connector"));
        assert!(says(&["Sentry"]).contains("Its connector Sentry goes too."));
        let several = says(&["Sentry", "linear"]);
        assert!(several.contains("Its connectors linear and Sentry go too."));
    }
}
