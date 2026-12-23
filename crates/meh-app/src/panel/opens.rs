use super::Side;
use crate::shell::{At, Shell};
use gpui_kit::*;
use meh_client::{
    files::Opened,
    link::needs_a_newer_mehd,
    said::{BlockRef, Opens},
    tabs::Tab,
    views::{CHANGE, FILE, what_opens},
};
use meh_proto::{extension::ours_in, id::ThreadId};
use serde_json::{Value, json};

impl Side {
    pub fn wants_file(&mut self, written: String) {
        self.clicked = Some(written);
    }

    pub fn still_wants(&mut self, thread: ThreadId, written: &str) -> bool {
        let is_it = |clicked: &mut String| clicked == written;
        self.thread == Some(thread) && self.clicked.take_if(is_it).is_some()
    }
}

impl Shell {
    pub(super) fn that_opens(&self, what: &str, cx: &App) -> Option<String> {
        let its = what_opens(&self.hub.read(cx).index, what).map(str::to_owned);
        its.or_else(|| {
            let tried = self.tried(cx)?;
            let ours = ours_in(&tried.is.as_ref()?.manifest).ok()?;
            (ours.opens.as_deref() == Some(what)).then(|| tried.extension.clone())
        })
    }

    fn cant_open(&mut self, what: &str, cx: &mut Context<Self>) {
        if self.has_an_older_gateway(cx) {
            let gateway = self.hub.read(cx).gateway_name();
            return self.failed("Couldn't open that", &needs_a_newer_mehd(&gateway), cx);
        }
        let state = &self.hub.read(cx).index.state;
        let opens = |manifest: &str| {
            let ours = ours_in(manifest).ok();
            ours.is_some_and(|ours| ours.opens.as_deref() == Some(what))
        };
        let all = state.extensions.iter();
        let removed = all.filter(|(id, kept)| !state.shows(id) && opens(&kept.manifest));
        let removed: Vec<_> = removed.map(|(id, _)| state.extension_name(id)).collect();
        for name in removed {
            let how = "Add it in Settings, under Extensions.";
            self.failed(format!("{name} was removed"), how, cx);
        }
    }

    fn open_with(&mut self, what: &str, at: Value, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.that_opens(what, cx) else {
            return self.cant_open(what, cx);
        };
        let is_here = self.kept.panel_open && self.side.tool().as_ref() == Some(&id);
        match is_here && !at.is_null() {
            true => self.show_tool(at, window, cx),
            false => self.open_tool(&id, at, window, cx),
        }
    }

    pub(super) fn open_changes(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let at = match path {
            "" => Value::Null,
            path => json!({"change": path}),
        };
        self.open_with(CHANGE, at, window, cx);
    }

    pub fn show_file(&mut self, opened: Opened, window: &mut Window, cx: &mut Context<Self>) {
        match opened {
            Opened::Text { path, line } => {
                let at = match line {
                    Some(line) => json!({"file": path, "line": line}),
                    None => json!({"file": path}),
                };
                self.open_with(FILE, at, window, cx);
            }
            Opened::Picture { path, .. } => self.open_tab(Tab::picture(&path), window, cx),
            Opened::Saves { .. } => {}
        }
    }

    pub fn open_from_page(
        &mut self,
        name: Opens,
        detail: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match name {
            Opens::Thread => {
                if let Ok(thread) = detail.parse() {
                    self.go(At::Thread(thread), window, cx);
                }
            }
            Opens::Changes => self.open_changes(detail, window, cx),
            Opens::Page => self.open_page(detail, window, cx),
            Opens::File => {
                if let Some(thread) = self.side.thread {
                    self.open_file(thread, detail.to_owned(), window, cx);
                }
            }
            Opens::Attachment => {
                let at = detail
                    .split_once('/')
                    .and_then(|(seq, index)| seq.parse().ok().zip(index.parse().ok()));
                if let Some((seq, index)) = at {
                    self.open_block(BlockRef { seq, index }, window, cx);
                }
            }
        }
    }
}
