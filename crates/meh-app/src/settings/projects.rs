mod page;

pub use page::{ITS_CONNECTORS, ITS_SKILLS};

use crate::{
    overlays::{Line, then},
    shell::{At, Shell},
    theme::look,
    ui::{
        self, Weight,
        rows::{Head, Row, group},
    },
};
use gpui_kit::*;
use meh_client::{activity::Asked, formatting, project_icon, sidebar::Page};
use meh_link::{
    api::{
        projects::RemoveProject,
        settings::{Change, Named},
    },
    shared::Project,
};
use meh_proto::id::ProjectId;

impl Shell {
    pub fn render_projects(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let can_admin = self.hub.read(cx).may(meh_link::api::Scope::Admin);
        let add = can_admin.then(|| {
            ui::button("add-project-here", "Add project", Weight::Main, cx)
                .on_click(cx.listener(|shell, _, window, cx| shell.add_project(window, cx)))
        });
        let state = &self.hub.read(cx).index.state;
        let icons = project_icon::all(&state.projects);
        let projects = state.projects.iter();
        let mut projects: Vec<_> = projects.map(|(id, its)| (*id, its.clone())).collect();
        projects.sort_by_key(|(_, project)| project.name.to_lowercase());
        let search = self.search_page(Page::Projects, projects.len(), window, cx);
        projects.retain(|(_, project)| {
            let also = [project.remote.as_deref(), project.group.as_deref()];
            search.finds(&project.name, &also)
        });
        let look = look(cx);
        let hub = self.hub.read(cx);
        let rows = projects.into_iter().enumerate().map(|(at, (id, project))| {
            let from = self.where_from(id, &project, cx);
            let tile = match icons.get(&id) {
                Some(icon) => crate::icon_tiles::project_tile(
                    icon,
                    px(20.),
                    px(5.),
                    px(11.),
                    px(9.5),
                    hub,
                    cx,
                )
                .into_any_element(),
                None => ui::icon(meh_client::icons::PROJECT)
                    .text_color(look.quiet)
                    .into_any_element(),
            };
            let row = Row::new(project.name.clone()).lead(tile);
            let row = match (project.on_github(), &project.remote) {
                (Some(repository), _) => row.detail(repository),
                (None, Some(_)) => row.code(from),
                (None, None) => row.detail(from),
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
            ui::nothing_found(cx)
        } else if rows.is_empty() {
            ui::quiet("A project is a git repository that agents work on.", cx).into_any_element()
        } else {
            group(rows)
        };
        let mut head = Head::new("Projects");
        if let Some(add) = add {
            head = head.action(add);
        }
        let head = head.render();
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
                format!("Folder on {}", formatting::all(&on))
            };
        }
        if on.is_empty() {
            "No remote".into()
        } else {
            format!("Only on {}, because it has no remote", formatting::all(&on))
        }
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
        let activity = Line::new("Activity", move |shell, window, cx| {
            let its = Asked {
                project: Some(id.into()),
                ..Asked::default()
            };
            shell.show_activity(its, window, cx);
        });
        self.show_menu(at, vec![rename, activity, remove], window, cx);
    }
}

fn what_goes_with_it(mut connectors: Vec<String>) -> String {
    connectors.sort_by_key(|name| name.to_lowercase());
    let also = match connectors.len() {
        0 => String::new(),
        1 => format!(" Its connector {} is removed too.", connectors[0]),
        _ => format!(
            " Its connectors {} are removed too.",
            formatting::all(&connectors)
        ),
    };
    format!(
        "This removes the project from all devices.{also} Its folders and its threads' branches are kept."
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
        assert!(says(&["Sentry"]).contains("Its connector Sentry is removed too."));
        let several = says(&["Sentry", "linear"]);
        assert!(several.contains("Its connectors linear and Sentry are removed too."));
    }
}
