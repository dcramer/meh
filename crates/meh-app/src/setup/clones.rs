use crate::{
    names::Named as _,
    rows::Row,
    setup::{
        Setup, Step,
        first_run::{answer, group},
    },
    shell::Shell,
    ui::{self, Weight, busy, field, text},
};
use gpui_kit::*;
use meh_client::words;
use meh_link::api::{CloneFolders, WorkerCommand, WorkerInfo};
use meh_proto::id::DeviceId;

const FOLDER: &str = "Folder";

impl Shell {
    pub fn clones_row(
        &self,
        id: DeviceId,
        info: &WorkerInfo,
        cx: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let now = info.clones_to.clone()?;
        let row = Row::new("Cloned repos").detail(now.clone());
        let row = match info.online {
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
        let asked = link.ask_worker::<CloneFolders>(worker, WorkerCommand::FindCloneFolders);
        self.ask_either(asked, window, cx, move |shell, found, _, _| {
            if let Some(Setup {
                step:
                    Step::Clones {
                        worker: on,
                        folders,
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(link), Some(setup)) = (self.link(cx), &mut self.setup) else {
            return;
        };
        setup.waiting = true;
        let command = WorkerCommand::CloneTo {
            folder: Some(typed),
        };
        let asked = link.ask_worker::<String>(worker, command);
        self.ask_either(asked, window, cx, move |shell, saved, window, cx| {
            let is_open = matches!(
                &shell.setup,
                Some(Setup { step: Step::Clones { worker: on, .. }, .. }) if *on == worker
            );
            let name = shell.hub.read(cx).device_name(worker);
            match saved {
                Ok(folder) => {
                    if is_open {
                        shell.close_setup(window, cx);
                    }
                    shell.toast(format!("{name} clones repos into {folder} now"), None, cx);
                }
                Err(why) if is_open => shell.setup_failed(why, cx),
                Err(why) => shell.toast(format!("Couldn't change it on {name}: {why}"), None, cx),
            }
        });
        cx.notify();
    }

    pub fn render_clones(
        &self,
        worker: DeviceId,
        folders: Option<&CloneFolders>,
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
        let words = format!(
            "For projects {name} doesn't have yet. It makes the folder if it isn't there. What's cloned already stays where it is."
        );
        content.push(text(words, cx).into_any_element());
        let save = self.next_button("Save", !typed.is_empty(), cx);
        content.push(self.foot(None, vec![save], cx));
        (title, content)
    }
}
