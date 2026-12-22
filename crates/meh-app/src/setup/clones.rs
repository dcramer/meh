use crate::{
    logos,
    names::Named as _,
    rows::{Row, section},
    setup::{
        Setup, Step,
        first_run::{answer, group},
    },
    shell::Shell,
    ui::{self, Weight, busy, field, text},
};
use gpui_kit::*;
use meh_client::words;
use meh_link::api::{
    CloneFolders, WorkerInfo,
    devices::{GetCloneFolders, UseCloneFolder},
    projects::UseProjectFolder,
};
use meh_proto::id::{DeviceId, ProjectId};

const FOLDER: &str = "Folder";

impl Shell {
    pub fn clones_row(
        &self,
        id: DeviceId,
        info: &WorkerInfo,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let now = info.projects.clones_to.clone()?;
        let row = Row::new("Cloned repos").code(now.clone());
        let row = match self.hub.read(cx).index.device(id).is_online() {
            false => row,
            true => row.control(
                ui::button("change-clones", "Change", Weight::Plain, cx)
                    .named("Change where repos are cloned")
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.choose_clones(id, now.clone(), window, cx)
                    })),
            ),
        };
        Some(row.render(cx))
    }

    fn choose_clones(
        &mut self,
        worker: DeviceId,
        now: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let step = Step::Clones {
            worker,
            folders: None,
            moves: true,
        };
        let mut setup = Setup::new(step, "~/src", window, cx);
        let is_new = |setup: &Setup| matches!(setup.step, Step::Joined { .. });
        setup.before = self.setup.take().filter(is_new).map(Box::new);
        setup.field.update(cx, |field, cx| {
            field.set_value(now, window, cx);
            field.focus(window, cx);
            field.select_all(window, cx);
        });
        self.setup = Some(setup);
        let asked = link.ask(GetCloneFolders { device: worker });
        self.ask_either(asked, window, cx, move |shell, found, _, _| {
            if let Some(Setup {
                step:
                    Step::Clones {
                        worker: on,
                        folders,
                        ..
                    },
                ..
            }) = &mut shell.setup
                && *on == worker
            {
                *folders = Some(found.unwrap_or_default());
            }
        });
        cx.notify();
    }

    pub fn save_clones(
        &mut self,
        worker: DeviceId,
        typed: String,
        moves: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(link), Some(setup)) = (self.link(cx), &mut self.setup) else {
            return;
        };
        setup.waiting = true;
        let asked = link.ask(UseCloneFolder {
            device: worker,
            folder: Some(typed),
            move_repos: moves,
        });
        self.ask_either(asked, window, cx, move |shell, saved, window, cx| {
            let is_open = matches!(
                &shell.setup,
                Some(Setup { step: Step::Clones { worker: on, .. }, .. }) if *on == worker
            );
            let name = shell.hub.read(cx).device_name(worker);
            match saved {
                Ok(_) => {
                    if is_open {
                        shell.close_setup(window, cx);
                    }
                }
                Err(why) if is_open => shell.setup_failed(why, cx),
                Err(why) => shell.failed(format!("Couldn't change it on {name}"), &why, cx),
            }
        });
        cx.notify();
    }

    pub fn render_clones(
        &self,
        worker: DeviceId,
        folders: Option<&CloneFolders>,
        moves: bool,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let name = self.hub.read(cx).device_name(worker);
        let title = format!("Where should {name} clone repos?");
        let Some(setup) = &self.setup else {
            return (title, vec![]);
        };
        let typed = setup.field.read(cx).value().trim().to_owned();
        let mut content = vec![field(FOLDER, &setup.field, cx)];
        let suggests = |at: usize, path: &str, detail: String, cx: &mut Context<Self>| {
            let to = path.to_owned();
            answer(("clones", at), path.to_owned(), detail, false, cx).on_click(cx.listener(
                move |shell, _, window, cx| {
                    if let Some(setup) = &shell.setup {
                        let to = to.clone();
                        setup
                            .field
                            .update(cx, |field, cx| field.set_value(to, window, cx));
                    }
                    cx.notify();
                },
            ))
        };
        match folders {
            None => content.push(busy("Looking for folders with repos", cx)),
            Some(folders) => {
                let found = folders.found.iter().map(|folder| {
                    let has = words::count(folder.repositories as u64, "repo");
                    (folder.path.clone(), format!("{has} there now"))
                });
                let own = (!folders.own.is_empty())
                    .then(|| (folders.own.clone(), "meh's own folder".to_owned()));
                let rows: Vec<_> = found
                    .chain(own)
                    .filter(|(path, _)| *path != typed)
                    .enumerate()
                    .map(|(at, (path, detail))| suggests(at, &path, detail, cx))
                    .collect();
                if !rows.is_empty() {
                    content.push(group(rows).into_any_element());
                }
            }
        }
        content.extend(self.offer_to_move_clones(worker, &typed, moves, cx));
        let words =
            format!("For projects {name} doesn't have yet. It makes the folder if it isn't there.");
        content.push(text(words, cx).into_any_element());
        let save = self.next_button("Save", !typed.is_empty(), cx);
        content.push(self.foot(None, vec![save], cx));
        (title, content)
    }

    fn offer_to_move_clones(
        &self,
        worker: DeviceId,
        typed: &str,
        moves: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let there = &index.workers.get(&worker)?.projects;
        let is_the_same = there.clones_to.as_deref() == Some(typed);
        let its = there.folders.iter();
        let its = its.filter(|(_, folder)| folder.is_with_clones);
        let mut its: Vec<_> = its
            .map(|(id, _)| meh_client::project_name(index, *id))
            .collect();
        if typed.is_empty() || is_the_same || its.is_empty() {
            return None;
        }
        its.sort_by_key(|name| name.to_lowercase());
        let label = match &its[..] {
            [name] => format!("Move {name} there"),
            several => format!("Move {} there", words::count(several.len() as u64, "repo")),
        };
        let names = match its.len() {
            1 => String::new(),
            _ => words::all(&its),
        };
        Some(self.move_switch(label, names, moves, cx))
    }

    fn move_switch(
        &self,
        label: String,
        detail: String,
        on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let switch = ui::switch("moves", label.clone(), on, cx).on_click(cx.listener(
            move |shell, _, _, cx| {
                if let Some(setup) = &mut shell.setup
                    && let Step::Clones { moves, .. } | Step::Folder { moves, .. } = &mut setup.step
                {
                    (*moves, setup.trouble) = (!on, None);
                }
                cx.notify();
            },
        ));
        let row = Row::new(label).detail(detail).control(switch).render(cx);
        group(vec![row]).into_any_element()
    }

    pub fn render_folders_of(
        &self,
        project: ProjectId,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let hub = self.hub.read(cx);
        let workers = hub.index.workers.iter();
        let its = workers.filter_map(|(worker, info)| {
            let folder = info.projects.folders.get(&project)?.clone();
            let name = hub.device_name(*worker);
            let is_on = hub.index.device(*worker).is_online();
            let icon = logos::device(hub, *worker);
            Some((name, *worker, is_on, folder, icon))
        });
        let mut its: Vec<_> = its.collect();
        its.sort_by_key(|(name, ..)| name.to_lowercase());
        let rows = its.into_iter().enumerate();
        let is_folder = hub.index.state.is_folder(project);
        let rows = rows.map(|(at, (name, worker, is_on, folder, icon))| {
            let row = Row::new(name.clone())
                .icon(icon, cx)
                .code(folder.shown.clone());
            if !is_on || is_folder {
                return row.render(cx);
            }
            let moves = folder.moves_to.map(|to| {
                let label = format!("Move to {to}");
                let asked = UseProjectFolder {
                    project,
                    device: worker,
                    path: None,
                    move_repo: true,
                };
                ui::button(("move-repo", at), label, Weight::Plain, cx).on_click(cx.listener(
                    move |shell, _, window, cx| shell.save_folder(asked.clone(), window, cx),
                ))
            });
            let change = ui::button(("change-folder", at), "Change", Weight::Plain, cx)
                .named(format!("Change its folder on {name}"))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.choose_folder(project, worker, folder.shown.clone(), window, cx)
                }));
            let controls = div().flex().gap(px(8.)).children(moves).child(change);
            row.control(controls).render(cx)
        });
        let rows: Vec<_> = rows.collect();
        let title = if is_folder { FOLDER } else { "Checkouts" };
        (!rows.is_empty()).then(|| section(title, rows))
    }

    fn choose_folder(
        &mut self,
        project: ProjectId,
        worker: DeviceId,
        now: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let step = Step::Folder {
            project,
            worker,
            moves: true,
        };
        let setup = Setup::new(step, "~/src/api", window, cx);
        setup.field.update(cx, |field, cx| {
            field.set_value(now, window, cx);
            field.focus(window, cx);
            field.select_all(window, cx);
        });
        self.setup = Some(setup);
        cx.notify();
    }

    pub fn save_folder(
        &mut self,
        asked: UseProjectFolder,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let (project, worker) = (asked.project, asked.device);
        if let Some(setup) = &mut self.setup {
            setup.waiting = true;
        }
        let asked = link.ask(asked);
        self.ask_either(asked, window, cx, move |shell, saved, window, cx| {
            let is_open = matches!(
                &shell.setup,
                Some(Setup { step: Step::Folder { project: of, worker: on, .. }, .. })
                    if (*of, *on) == (project, worker)
            );
            let name = shell.hub.read(cx).device_name(worker);
            match saved {
                Ok(_) if is_open => shell.close_setup(window, cx),
                Ok(_) => {}
                Err(why) if is_open => shell.setup_failed(why, cx),
                Err(why) => shell.failed(format!("Couldn't change it on {name}"), &why, cx),
            }
        });
        cx.notify();
    }

    pub fn render_folder(
        &self,
        project: ProjectId,
        worker: DeviceId,
        moves: bool,
        cx: &mut Context<Self>,
    ) -> (String, Vec<AnyElement>) {
        let hub = self.hub.read(cx);
        let its = meh_client::project_name(&hub.index, project);
        let title = format!("Where should {its} be on {}?", hub.device_name(worker));
        let Some(setup) = &self.setup else {
            return (title, vec![]);
        };
        let there = hub.index.workers.get(&worker);
        let now = there.and_then(|info| info.projects.folders.get(&project));
        let typed = setup.field.read(cx).value().trim().to_owned();
        let is_new = !typed.is_empty() && now.is_none_or(|now| now.shown != typed);
        let detail = match moves {
            true => "Its threads go along",
            false => "Its threads stay with the old one",
        };
        let label = "Move the repo there".to_owned();
        let save = self.next_button("Save", is_new, cx);
        let content = vec![
            field(FOLDER, &setup.field, cx),
            self.move_switch(label, detail.to_owned(), moves, cx),
            self.foot(None, vec![save], cx),
        ];
        (title, content)
    }
}
