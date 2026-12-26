use super::AROUND;
use crate::{
    large::Large,
    look::look,
    shell::Shell,
    ui::{self, sentence},
};
use gpui_kit::*;
use meh_client::{
    blocks,
    files::{
        self, Linked,
        in_view::{ToBring, the_one_that_saves, to_bring},
    },
    frames,
    said::BlockRef,
    tabs::Key,
};
use meh_proto::{cards::Kind, ui::View};
use std::{collections::BTreeMap, sync::Arc};

const MOST_AT_ONCE: usize = 8;

type Picture = Result<Arc<Image>, String>;
pub(super) type InView = BTreeMap<String, Picture>;

pub(super) enum SaveAction {
    File(Linked),
    Block {
        key: Key,
        at: BlockRef,
        name: String,
    },
}

fn cant_show(view: &mut InView, path: String, why: String) {
    if !view.get(&path).is_some_and(Result::is_ok) {
        view.insert(path, Err(why));
    }
}

impl Shell {
    fn bring_picture(
        &self,
        linked: Linked,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Picture, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let Some(link) = self.link(cx) else { return };
        let asked = link
            .clone()
            .run(async move { files::whole(&link, linked).await });
        self.ask_either(asked, window, cx, move |shell, picture, window, cx| {
            let picture = picture.and_then(|bytes| {
                let format = image_format(&bytes).ok_or("that isn't a picture")?;
                Ok(Arc::new(Image::from_bytes(format, bytes)))
            });
            then(shell, picture, window, cx);
        });
    }

    pub(super) fn follow_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(View::File { path }) = self.side.view()
            && let Some((_, mime)) = files::viewed_kind(path)
            && let (Some(thread), Some(link)) = (self.side.thread, self.link(cx))
        {
            let path = path.clone();
            let same = self
                .side
                .file_view
                .as_ref()
                .is_some_and(|(shown, large)| shown == &path && !large.is_retryable(cx));
            if !same {
                let large =
                    Large::new_file(path.clone(), mime, 0, (&link, thread), self, window, cx);
                self.side.file_view = Some((path, large));
                self.tell_pages_whats_around(cx);
            }
            self.side.files.clear();
            self.side.files_to_come.clear();
            return;
        }
        self.side.file_view = None;
        let ToBring { pictures, others } = self.side.view().map(to_bring).unwrap_or_default();
        self.side.files.retain(|path, _| pictures.contains(path));
        for (path, why) in others {
            self.side.files.insert(path, Err(why.to_owned()));
        }
        self.side.files_to_come = pictures;
        for _ in 0..MOST_AT_ONCE {
            self.bring_the_next(window, cx);
        }
    }

    fn bring_the_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(thread), Some(shown)) = (self.side.thread, &self.side.view) else {
            return;
        };
        let shown = Arc::downgrade(shown);
        let Some(path) = self.side.files_to_come.pop_front() else {
            return;
        };
        let linked = Linked {
            thread,
            path: path.clone(),
        };
        self.bring_picture(linked, window, cx, move |shell, picture, window, cx| {
            let now = shell.side.view.as_ref().map(Arc::downgrade);
            if !now.is_some_and(|now| now.ptr_eq(&shown)) {
                return;
            }
            match picture {
                Ok(picture) => drop(shell.side.files.insert(path, Ok(picture))),
                Err(why) => cant_show(&mut shell.side.files, path, sentence(&why)),
            }
            shell.bring_the_next(window, cx);
        });
    }

    pub(super) fn render_file_alone(&self, path: &str, cx: &mut Context<Self>) -> AnyElement {
        if let Some((shown, large)) = &self.side.file_view
            && shown == path
        {
            return large.render(cx);
        }
        match self.side.files.get(path) {
            Some(Ok(picture)) => in_the_middle(picture, cx),
            Some(Err(_)) => div()
                .px(px(AROUND))
                .child(self.render_file(path, cx))
                .into_any_element(),
            None => div().into_any_element(),
        }
    }

    pub(super) fn render_file(&self, path: &str, cx: &mut Context<Self>) -> AnyElement {
        match self.side.files.get(path) {
            Some(Ok(picture)) => img(picture.clone())
                .max_w_full()
                .object_fit(ObjectFit::ScaleDown)
                .into_any_element(),
            Some(Err(why)) => super::view::nothing(path, why, cx).into_any_element(),
            None => div().into_any_element(),
        }
    }

    pub(super) fn save_on_screen(&self, cx: &App) -> Option<SaveAction> {
        let thread = self
            .side
            .thread
            .filter(|_| self.side_trouble(cx).is_none())?;
        match self.side.tabs.at.as_ref()? {
            key @ (Key::File(path) | Key::Picture(path)) => {
                let is_picture = self
                    .side
                    .larges
                    .get(key)
                    .and_then(|large| large.page.read(cx).only().map(Kind::of))
                    == Some(Kind::Picture);
                (!is_picture).then(|| {
                    SaveAction::File(Linked {
                        thread,
                        path: path.clone(),
                    })
                })
            }
            key @ Key::Block { seq, index } => {
                let large = self.side.larges.get(key)?;
                let page = large.page.read(cx);
                let block = page.only()?;
                let can_save = !page.went_with_its_thread()
                    && Kind::of(block) != Kind::Picture
                    && blocks::saved(block).is_some();
                can_save.then(|| SaveAction::Block {
                    key: key.clone(),
                    at: BlockRef {
                        seq: *seq,
                        index: *index,
                    },
                    name: frames::file_name(block),
                })
            }
            Key::Tool(_) => {
                let is_picture_file = self
                    .side
                    .file_view
                    .as_ref()
                    .and_then(|(_, large)| large.page.read(cx).only().map(Kind::of))
                    == Some(Kind::Picture);
                if is_picture_file {
                    return None;
                }
                let path = the_one_that_saves(self.side.view()?)?.to_owned();
                Some(SaveAction::File(Linked { thread, path }))
            }
            Key::Page(_)
            | Key::Gallery(_)
            | Key::Screen { .. }
            | Key::Things
            | Key::PullRequest(_) => None,
        }
    }

    pub(super) fn render_save_action(
        &self,
        action: SaveAction,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = match &action {
            SaveAction::File(linked) => format!("Save {}", linked.name()),
            SaveAction::Block { name, .. } => format!("Save {name}"),
        };
        ui::icon_button("save-file", "download", name, &self.holes, cx)
            .on_click(cx.listener(move |shell, _, window, cx| match &action {
                SaveAction::File(linked) => shell.save_file(linked.clone(), window, cx),
                SaveAction::Block { key, at, .. } => {
                    let asked = shell
                        .side
                        .larges
                        .get(key)
                        .and_then(|large| large.page.read(cx).saves_block(*at));
                    shell.gets_block(asked, window, cx, Self::save_block);
                }
            }))
            .into_any_element()
    }
}

fn in_the_middle(picture: &Arc<Image>, cx: &App) -> AnyElement {
    let picture = img(picture.clone())
        .max_w_full()
        .max_h_full()
        .object_fit(ObjectFit::ScaleDown);
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .p(px(AROUND))
        .bg(look(cx).ink)
        .child(picture)
        .into_any_element()
}

pub(crate) fn image_format(bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::Png),
        [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', ..] => Some(ImageFormat::Gif),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(ImageFormat::Webp),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_picture_stays_when_its_next_one_doesnt_come() {
        let mut view = InView::new();
        cant_show(&mut view, "a.png".to_owned(), "No answer.".to_owned());
        assert!(view["a.png"].is_err());
        let picture = Image::from_bytes(ImageFormat::Png, vec![]);
        view.insert("a.png".to_owned(), Ok(Arc::new(picture)));
        cant_show(&mut view, "a.png".to_owned(), "No answer.".to_owned());
        assert!(view["a.png"].is_ok());
    }
}
