use crate::{motion, overlays::Then, shell::Shell, theme::look, toasts, ui};
use gpui_kit::*;
use meh_client::{
    file_download::{self, To, Went},
    files::{self, Linked, Opened},
    webview_inbound::BlockRef,
};
use meh_link::client::ClientError;
use meh_proto::id::ThreadId;
use std::{future::Future, path::PathBuf, rc::Rc};

const WIDTH: f32 = 300.;

pub struct FileDownload {
    linked: Linked,
    name: String,
    got: (u64, u64),
    _comes: Task<()>,
}

fn where_to(name: &str, cx: &App) -> impl Future<Output = Option<To>> + use<> {
    let home = std::env::home_dir().unwrap_or_default();
    let downloads = home.join("Downloads");
    let starts_in = if downloads.is_dir() {
        &downloads
    } else {
        &home
    };
    let asked = cx.prompt_for_new_path(starts_in, Some(name));
    async move {
        match asked.await {
            Ok(Ok(chosen)) => chosen.map(To::File),
            Ok(Err(_)) | Err(_) => Some(To::Folder(downloads)),
        }
    }
}

impl Shell {
    pub fn open_file(
        &mut self,
        thread: ThreadId,
        written: String,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let name = files::name_in(&written);
        let linked = Linked {
            thread,
            path: written.clone(),
        };
        self.side.wants_file(written.clone(), expanded);
        let asked = link
            .clone()
            .run(async move { files::open(&link, linked).await });
        self.ask_either(asked, window, cx, move |shell, opened, window, cx| {
            let opened = match opened {
                Ok(opened) => opened,
                Err(why) => return shell.failed(format!("Couldn't open {name}"), &why, cx),
            };
            let Some(expanded) = shell.side.still_wants(thread, &written) else {
                return;
            };
            if let Opened::Saves { path } = opened {
                return shell.save_file(Linked { thread, path }, window, cx);
            }
            shell.show_file(opened, expanded, window, cx);
        });
    }

    pub fn open_resource(
        &mut self,
        thread: ThreadId,
        at: BlockRef,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(link) = self.link(cx) else { return };
        let key = format!("resource:{}/{}", at.seq, at.index);
        self.side.wants_file(key.clone(), expanded);
        let asked = link
            .clone()
            .run(async move { files::open_resource(&link, thread, at.seq, at.index).await });
        self.ask_either(asked, window, cx, move |shell, opened, window, cx| {
            let opened = match opened {
                Ok(opened) => opened,
                Err(why) => return shell.failed("Couldn't open that resource", &why, cx),
            };
            let Some(expanded) = shell.side.still_wants(thread, &key) else {
                return;
            };
            if let Opened::Saves { path } = opened {
                return shell.save_file(Linked { thread, path }, window, cx);
            }
            shell.show_file(opened, expanded, window, cx);
        });
    }

    pub fn save_file(&mut self, linked: Linked, window: &mut Window, cx: &mut Context<Self>) {
        if self.savings.iter().any(|saving| saving.linked == linked) {
            return;
        }
        let asked = where_to(&linked.name(), cx);
        cx.spawn_in(window, async move |shell, cx| {
            let Some(to) = asked.await else { return };
            let _ = shell.update_in(cx, |shell, window, cx| {
                shell.save_to(linked, to, window, cx);
            });
        })
        .detach();
    }

    fn save_to(&mut self, linked: Linked, to: To, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else { return };
        let name = match &to {
            To::File(path) => files::name_of(&path.to_string_lossy()),
            To::Folder(_) => linked.name(),
        };
        let mut coming = link.save(linked.clone(), to.clone());
        let its = linked.clone();
        let comes = cx.spawn_in(window, async move |shell, cx| {
            loop {
                let went = coming.news.recv().await;
                let went = went.unwrap_or(Went::Failed(ClientError::Lost));
                let goes_on = shell.update(cx, |shell, cx| {
                    cx.notify();
                    shell.file_went(&its, &to, went, cx)
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        });
        self.savings.retain(|saving| saving.linked != linked);
        self.savings.push(FileDownload {
            linked,
            name,
            got: (0, 0),
            _comes: comes,
        });
        cx.notify();
    }

    fn file_went(&mut self, linked: &Linked, to: &To, went: Went, cx: &mut Context<Self>) -> bool {
        let is_it = |saving: &FileDownload| saving.linked == *linked;
        match went {
            Went::Got { bytes, of } => {
                for saving in self.savings.iter_mut().filter(|it| is_it(it)) {
                    saving.got = (bytes, of);
                }
                return true;
            }
            Went::Saved(path) => self.saved(path, cx),
            Went::Failed(error) => {
                let why = self.hub.read(cx).why(&error);
                let (linked, to) = (linked.clone(), to.clone());
                let again: Then = Rc::new(move |shell, window, cx| {
                    shell.save_to(linked.clone(), to.clone(), window, cx);
                });
                let name = self.savings.iter().find(|it| is_it(it));
                let name = name.map_or_else(String::new, |saving| saving.name.clone());
                self.failed_for_now(format!("Couldn't save {name}"), &why, Some(again), cx);
            }
        }
        self.savings.retain(|saving| !is_it(saving));
        false
    }

    fn saved(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let name = files::name_of(&path.to_string_lossy());
        let folder = path.parent().and_then(|folder| folder.file_name());
        let folder = folder.map(|folder| format!("In {}", folder.to_string_lossy()));
        let shows: Then = Rc::new(move |_, _, cx| cx.reveal_path(&path));
        self.done_and_shows(format!("Saved {name}"), folder, shows, cx);
    }

    pub fn save_block(
        &mut self,
        name: String,
        bytes: Vec<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked = where_to(&name, cx);
        cx.spawn_in(window, async move |shell, cx| {
            let Some(to) = asked.await else { return };
            let its = name.clone();
            let write = async move { file_download::write(&to, &its, &bytes) };
            let written = cx.background_spawn(write).await;
            let _ = shell.update(cx, |shell, cx| match written {
                Ok(path) => shell.saved(path, cx),
                Err(error) => {
                    let why = error.to_string();
                    shell.failed(format!("Couldn't save {name}"), &why, cx);
                }
            });
        })
        .detach();
    }

    pub fn render_savings(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let look = look(cx);
        let paper = look.other_way_round();
        let savings = self.savings.iter();
        let cards = savings.map(|saving| {
            let (got, of) = saving.got;
            let so_far = file_download::so_far(got, of);
            let part = file_download::part(got, of);
            let linked = saving.linked.clone();
            let key = SharedString::from(format!("{}/{}", linked.thread, linked.path));
            let id = SharedString::from(format!("stop-{key}"));
            let stop = ui::close_button(&paper, id, format!("Stop saving {}", saving.name))
                .mr(px(-4.))
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.savings.retain(|saving| saving.linked != linked);
                    cx.notify();
                }));
            let words = div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(saving.name.clone()),
                )
                .child(div().text_color(paper.quiet).child(so_far));
            let bar = div()
                .absolute()
                .left(toasts::CORNER)
                .right(toasts::CORNER)
                .bottom_0()
                .h(px(3.))
                .child(div().h_full().w(relative(part)).bg(paper.quiet));
            let card = toasts::card(&look)
                .id(SharedString::from(format!("saving-{key}")))
                .relative()
                .occlude()
                .overflow_hidden()
                .w(px(WIDTH))
                .role(Role::Status)
                .child(words)
                .child(stop)
                .child(bar);
            let arrives = SharedString::from(format!("arrives-{key}"));
            let card = motion::arrive(card, arrives, motion::USUAL, cx);
            let its = div().relative().child(self.holes.record()).child(card);
            its.into_any_element()
        });
        cards.collect()
    }
}
