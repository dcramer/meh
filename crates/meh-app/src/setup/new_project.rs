use super::{Setup, Step, first_run::answer, online};
use crate::{
    shell::Shell,
    theme::look,
    ui::{self, busy, field, rows::group, text},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{formatting, now_ms};
use meh_link::{
    api::{
        LooseFile, LooseFiles, Unstarted,
        projects::{GetUnstarted, StartProject},
    },
    shared::Where,
};
use meh_proto::id::{DeviceId, ProjectId};

const MOST_NAMED: usize = 5;

#[derive(Default)]
pub struct Making {
    pub worker: Option<DeviceId>,
    at: Option<Unstarted>,
    commits: bool,
}

impl Shell {
    pub fn new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let on = match self.composer.start().on {
            Some(Where::Computer { id }) => Some(id),
            _ => None,
        };
        self.setup = None;
        self.ask_about_new(on, "", None, window, cx);
    }

    pub(super) fn ask_about_new(
        &mut self,
        on: Option<DeviceId>,
        name: &str,
        at: Option<Unstarted>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let online = online(self.hub.read(cx));
        let worker = on.filter(|id| online.contains(id) || at.is_some());
        let making = Making {
            worker: worker.or(online.first().copied()),
            at,
            commits: false,
        };
        let setup = Setup::new(Step::New(making), "my-app", window, cx);
        setup.field.update(cx, |field, cx| {
            field.set_value(name.to_owned(), window, cx);
        });
        let before = self.setup.take().and_then(|setup| match setup.step {
            Step::Project { .. } => Some(Box::new(setup)),
            _ => setup.before,
        });
        self.setup = Some(Setup { before, ..setup });
        self.setup_shown(window, cx);
    }

    fn making(&mut self) -> Option<&mut Making> {
        match &mut self.setup.as_mut()?.step {
            Step::New(making) => Some(making),
            _ => None,
        }
    }

    pub(super) fn look_for_new(
        &mut self,
        worker: DeviceId,
        path: String,
        why: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let id = self.setup.as_ref().map(|setup| setup.id);
        let device = worker;
        let asked = link.ask(GetUnstarted { device, path });
        self.ask_either(asked, window, cx, move |shell, seen, window, cx| {
            if shell.setup.as_ref().map(|setup| setup.id) != id {
                return;
            }
            let is_again = shell.making().is_some();
            match seen {
                Ok(seen) if is_again => {
                    if let Some(making) = shell.making() {
                        making.at = Some(seen);
                    }
                    shell.setup_failed(why, cx);
                }
                Ok(seen) => {
                    shell.setup_waits_no_more();
                    let name = seen.name.clone();
                    shell.ask_about_new(Some(worker), &name, Some(seen), window, cx);
                }
                Err(_) if is_again => shell.setup_failed(why, cx),
                Err(error) => shell.setup_failed(error, cx),
            }
        });
    }

    pub(super) fn new_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let has_files = self
            .making()
            .is_some_and(|making| making.at.as_ref().is_some_and(|at| at.files.is_some()));
        if !has_files {
            self.make_project(None, window, cx);
        }
    }

    fn make_project(
        &mut self,
        commit: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(setup) = self.setup.as_mut().filter(|setup| !setup.waiting) else {
            return;
        };
        let Step::New(making) = &mut setup.step else {
            return;
        };
        let Some(worker) = making.worker else { return };
        let name = match StartProject::read_name(&setup.field.read(cx).value()) {
            Ok(name) => name,
            Err(why) => return self.setup_failed(why, cx),
        };
        making.commits = commit.is_some();
        let path = making.at.as_ref().map(|at| at.path.clone());
        (setup.waiting, setup.trouble) = (true, None);
        let id = setup.id;
        let starts = StartProject {
            project: ProjectId::made_at(now_ms()),
            device: worker,
            name,
            path: path.clone(),
            commit,
        };
        self.does_then(starts, window, cx, move |shell, made, window, cx| {
            if shell.setup.as_ref().map(|setup| setup.id) != Some(id) {
                return made.map_or(Ok(()), |made| made.map(drop));
            }
            let Some(made) = made else {
                shell.setup_waits_no_more();
                return Ok(());
            };
            match (made, path) {
                (Ok(added), _) => shell.leave_projects(Some(added.project), window, cx),
                (Err(why), Some(path)) => {
                    shell.look_for_new(worker, path, why.words(), window, cx);
                }
                (Err(why), None) => shell.setup_failed(why.words(), cx),
            }
            Ok(())
        });
    }

    pub(super) fn render_new_project(
        &self,
        making: &Making,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let title = "New project".to_owned();
        let Some(setup) = &self.setup else {
            return (title, vec![]);
        };
        let mut content = vec![field("Name", &setup.field, cx)];
        let Some(worker) = making.worker else {
            content.push(busy("Waiting for a device", cx));
            content.push(self.foot(None, vec![], cx));
            return (title, content);
        };
        let hub = self.hub.read(cx);
        let info = hub.index.workers.get(&worker);
        let on = hub.device_name(worker);
        let words = match &making.at {
            None => info.and_then(|info| {
                Some(format!(
                    "Will be created in {}.",
                    info.projects.clones_to.as_ref()?
                ))
            }),
            Some(at) => Some(whats_there(at, &on)),
        };
        if making.at.is_none() {
            content.extend(self.which_device(making.worker, cx));
        }
        content.extend(words.map(|words| text(words, cx).into_any_element()));
        let files = making.at.as_ref().and_then(|at| at.files.as_ref());
        let next = match files {
            None => {
                let ready = !setup.field.read(cx).value().trim().is_empty();
                let label = match making.at.as_ref().is_some_and(|at| at.has_repositories) {
                    true => "Add",
                    false => "Create",
                };
                vec![self.next_button(label, ready, cx)]
            }
            Some(files) => {
                let first = named(&files.worth_a_look);
                let first = first.map(|named| format!("Check these files first: {named}"));
                let ink = look(cx).text;
                content
                    .extend(first.map(|words| text(words, cx).text_color(ink).into_any_element()));
                content.push(self.what_to_commit(files, making.commits, setup.waiting, cx));
                vec![]
            }
        };
        content.push(self.foot(None, next, cx));
        (title, content)
    }

    fn what_to_commit(
        &self,
        files: &LooseFiles,
        commits: bool,
        waiting: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let all = files.mark.as_ref().map(|mark| {
            let title = match files.count {
                1 => "Commit it".to_owned(),
                count => format!("Commit all {count} files"),
            };
            (
                title,
                "Included in every thread's worktree.",
                Some(mark.clone()),
            )
        });
        let none = (
            "Don't commit them",
            "They stay in the folder, but aren't available in threads.",
        );
        let none = match files.count {
            1 => (
                "Don't commit it",
                "It stays in the folder, but isn't available in threads.",
            ),
            _ => none,
        };
        let none = (none.0.to_owned(), none.1, None);
        let look = look(cx);
        let rows = all.into_iter().chain([none]).enumerate();
        let rows = rows.map(|(at, (title, detail, commit))| {
            let is_chosen = waiting && commits == commit.is_some();
            answer(("commit", at), title, detail, waiting, cx)
                .when(waiting && !is_chosen, |row| row.opacity(0.5))
                .when(is_chosen, |row| row.child(ui::spinner(&look)))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.make_project(commit.clone(), window, cx)
                }))
        });
        group(rows)
    }

    pub(super) fn offer_new(
        &self,
        worker: Option<DeviceId>,
        typed: &str,
        waiting: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if typed.starts_with(['/', '~']) {
            return None;
        }
        let name = StartProject::read_name(typed).ok();
        let title = match &name {
            Some(name) => format!("New project called {name}"),
            None => "New project".to_owned(),
        };
        let row = answer("new-project", title, "Starts empty.", waiting, cx)
            .when(waiting, |row| row.opacity(0.5))
            .child(super::first_run::chevron(cx))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if !waiting {
                    let name = name.clone().unwrap_or_default();
                    shell.ask_about_new(worker, &name, None, window, cx);
                }
            }));
        Some(group(vec![row]))
    }
}

fn whats_there(at: &Unstarted, on: &str) -> String {
    let shown = &at.shown;
    if at.has_repositories {
        return format!(
            "{shown} on {on} has repositories in it. Threads will run directly in this folder, without worktrees."
        );
    }
    match &at.files {
        None if at.is_there => format!("{shown} on {on} is empty."),
        None => format!("{shown} doesn't exist on {on} yet."),
        Some(files) if files.mark.is_none() => {
            format!("{shown} on {on} isn't in git, and has too many files to commit from here.")
        }
        Some(files) => {
            let count = formatting::count(files.count as u64, "file");
            let isnt = if files.count == 1 { "isn't" } else { "aren't" };
            let size = formatting::bytes(files.bytes);
            format!("{shown} on {on} has {count} ({size}) that {isnt} in git.")
        }
    }
}

fn named(files: &[LooseFile]) -> Option<String> {
    const BIG: u64 = 1_000_000;
    let name = |file: &LooseFile| match file.bytes {
        bytes if bytes < BIG => file.path.clone(),
        bytes => format!("{} ({})", file.path, formatting::bytes(bytes)),
    };
    let mut names: Vec<_> = files.iter().take(MOST_NAMED).map(name).collect();
    if files.len() > MOST_NAMED {
        names.push(format!("{} more", files.len() - MOST_NAMED));
    }
    (!names.is_empty()).then(|| names.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn seen(is_there: bool, files: Option<(usize, bool)>, has_repositories: bool) -> String {
        let at = Unstarted {
            path: "/home/dana/notes".into(),
            shown: "~/notes".into(),
            name: "notes".into(),
            is_there,
            files: files.map(|(count, can_commit)| LooseFiles {
                count,
                bytes: 2_300_000,
                worth_a_look: vec![],
                mark: can_commit.then(|| "1".into()),
            }),
            has_repositories,
        };
        whats_there(&at, "atlas")
    }

    #[test]
    fn says_what_is_at_a_path_before_anything_is_made() {
        assert_eq!(
            seen(false, None, false),
            "~/notes doesn't exist on atlas yet."
        );
        assert_eq!(seen(true, None, false), "~/notes on atlas is empty.");
        assert_eq!(
            seen(true, None, true),
            "~/notes on atlas has repositories in it. Threads will run directly in this folder, without worktrees."
        );
        assert_eq!(
            seen(true, Some((14, true)), false),
            "~/notes on atlas has 14 files (2.3 MB) that aren't in git."
        );
        assert_eq!(
            seen(true, Some((1, true)), false),
            "~/notes on atlas has 1 file (2.3 MB) that isn't in git."
        );
        assert!(seen(true, Some((0, false)), false).contains("too many"));
    }

    #[test]
    fn names_a_few_files_and_the_size_of_big_ones() {
        let file = |path: &str, bytes| LooseFile {
            path: path.into(),
            bytes,
        };
        assert_eq!(named(&[]), None);
        let two = [file(".env", 12), file("dump.sql", 140_000_000)];
        assert_eq!(named(&two).unwrap(), ".env, dump.sql (140 MB)");
        let many = vec![file("a", 1); 8];
        assert_eq!(named(&many).unwrap(), "a, a, a, a, a, 3 more");
    }
}
