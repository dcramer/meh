use crate::{
    logos,
    over::Line,
    shell::{At, Shell},
};
use gpui_kit::App;
use meh_client::sidebar::{self, Place, State};

impl Shell {
    pub fn jump_lines(&self, typed: &str, cx: &App) -> Vec<Line> {
        let hub = self.hub.read(cx);
        let index = &hub.index;
        let found = sidebar::jump(index, typed, meh_client::now_ms());
        found
            .into_iter()
            .map(|found| {
                let place = found.place;
                let mark = match place {
                    Place::Thread(thread) => index.threads.get(&thread).map(|listed| {
                        let summary = &listed.summary;
                        (State::of(summary), State::is_working(summary))
                    }),
                    _ => None,
                };
                let icon = match place {
                    Place::Thread(_) => None,
                    Place::Project(_) => Some("folder"),
                    Place::NewThread => Some("square-pen"),
                    Place::Archived => Some("archive"),
                    Place::AddProject => Some("folder-plus"),
                    Place::AddComputer => Some("server"),
                    Place::Keys => Some("keyboard"),
                    Place::Connector(_) => Some("plug"),
                    Place::Device(id) => Some(logos::device(hub, id)),
                    Place::Settings(_) | Place::Profile(_) | Place::ProjectSettings(_) => {
                        Some("settings")
                    }
                };
                Line {
                    icon,
                    mark,
                    detail: found.detail,
                    ..Line::new(found.title, move |shell, window, cx| match place {
                        Place::Thread(thread) => shell.go(At::Thread(thread), window, cx),
                        Place::Project(project) => shell.go(At::New(Some(project)), window, cx),
                        Place::NewThread => shell.new_thread(window, cx),
                        Place::Archived => shell.go(At::Archived, window, cx),
                        Place::AddProject => shell.add_project(window, cx),
                        Place::AddComputer => shell.add_computer(window, cx),
                        Place::Keys => shell.show_keys(window, cx),
                        Place::Profile(id) => shell.go(At::Profile(id), window, cx),
                        Place::Connector(id) => shell.go(At::Connector(id), window, cx),
                        Place::Device(id) => shell.go(At::Device(id), window, cx),
                        Place::Settings(page) => shell.go(At::Settings(page), window, cx),
                        Place::ProjectSettings(project) => {
                            shell.go(At::Project(project), window, cx)
                        }
                    })
                }
            })
            .collect()
    }
}
