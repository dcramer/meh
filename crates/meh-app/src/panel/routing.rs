use super::Side;
use crate::shell::{At, Shell};
use gpui_kit::*;
use meh_client::{
    cards::CardId,
    files::{self, Opened},
    replies::ReplyDestination,
    spaces::{self, MEMORY_FILE},
    tabs::{Key, SpacePanel, Tab},
    views::{CHANGE, FILE, what_opens},
    webview_inbound::{BlockRef, GalleryItem, Opens},
};
use meh_proto::{
    cards::{self, Kind},
    event::ReplyPart,
    id::ThreadId,
};
use serde_json::{Value, json};

#[derive(Clone, Debug, PartialEq, Eq)]
enum SpaceFileRoute {
    Brief {
        preview: bool,
    },
    Memory,
    Files {
        path: String,
        lines: Option<(u32, u32)>,
    },
    External,
}

fn split_line_range(link: &str) -> (&str, Option<(u32, u32)>) {
    for (at, mark) in link.match_indices([':', '#']) {
        let after = &link[at + 1..];
        let rest = match mark {
            "#" => match after.strip_prefix('L') {
                Some(rest) => rest,
                None => continue,
            },
            _ => after,
        };
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            continue;
        }
        let (from_str, tail) = rest.split_at(digits);
        let Ok(from) = from_str.parse::<u32>() else {
            continue;
        };
        if from == 0 {
            continue;
        }
        if tail.is_empty() {
            return (&link[..at], Some((from, from)));
        }
        if let Some(after_dash) = tail.strip_prefix('-') {
            let to_str = if mark == "#" {
                after_dash.strip_prefix('L').unwrap_or(after_dash)
            } else {
                after_dash
            };
            if let Ok(to) = to_str.parse::<u32>()
                && to >= from
            {
                return (&link[..at], Some((from, to)));
            }
        }
    }
    (link, None)
}

fn reply_part_lines(part: Option<&ReplyPart>) -> Option<(u32, u32)> {
    match part {
        Some(ReplyPart::Lines { from, to }) if *from > 0 => Some((*from, (*to).max(*from))),
        Some(ReplyPart::Selection {
            from: Some(from),
            to,
            ..
        }) if *from > 0 => Some((*from, to.unwrap_or(*from).max(*from))),
        Some(ReplyPart::Prose {
            line: Some(line), ..
        }) if *line > 0 => Some((*line, *line)),
        _ => None,
    }
}

fn is_external_path(path: &str) -> bool {
    path.starts_with('/')
        || path.starts_with('\\')
        || path == "~"
        || path.starts_with("~/")
        || path.starts_with("~\\")
        || path == ".."
        || path.starts_with("../")
        || path.starts_with("..\\")
        || (path.len() >= 3
            && path.as_bytes()[0].is_ascii_alphabetic()
            && path.as_bytes()[1] == b':'
            && matches!(path.as_bytes()[2], b'/' | b'\\'))
}

fn is_space_files_viewable(path: &str) -> bool {
    if let Some(mime) = cards::mime_of(path) {
        return matches!(Kind::of_file(mime, path, false), Kind::Prose | Kind::Code);
    }
    if meh_client::syntax::Language::from_path(path) != meh_client::syntax::Language::Plain {
        return true;
    }
    match cards::ending_of(path).as_deref() {
        None => true,
        Some(ext) => matches!(
            ext,
            "txt"
                | "text"
                | "log"
                | "markdown"
                | "mdown"
                | "mkd"
                | "rst"
                | "org"
                | "adoc"
                | "ini"
                | "cfg"
                | "conf"
                | "env"
                | "properties"
                | "rb"
                | "php"
                | "pl"
                | "lua"
                | "zig"
                | "ex"
                | "exs"
                | "erl"
                | "hs"
                | "ml"
                | "r"
                | "dart"
                | "nix"
                | "vue"
                | "svelte"
                | "astro"
                | "graphql"
                | "gql"
                | "proto"
                | "tf"
                | "hcl"
        ),
    }
}

fn route_space_file(
    path: &str,
    part: Option<&ReplyPart>,
    allow_legacy_bare_file: bool,
) -> SpaceFileRoute {
    let (clean, parsed_lines) = split_line_range(path);
    let clean = clean.strip_prefix("./").unwrap_or(clean);
    let lines = reply_part_lines(part).or(parsed_lines);
    if clean == "BRIEF.md" {
        return SpaceFileRoute::Brief { preview: false };
    }
    if clean == "AGENTS.md" {
        return SpaceFileRoute::Brief { preview: true };
    }
    if clean == MEMORY_FILE {
        return SpaceFileRoute::Memory;
    }
    if let Some(rel) = clean.strip_prefix("files/")
        && !rel.is_empty()
    {
        if !is_space_files_viewable(rel) {
            return SpaceFileRoute::External;
        }
        return SpaceFileRoute::Files {
            path: rel.to_owned(),
            lines,
        };
    }
    if allow_legacy_bare_file
        && !clean.is_empty()
        && !is_external_path(clean)
        && is_space_files_viewable(clean)
    {
        return SpaceFileRoute::Files {
            path: clean.to_owned(),
            lines,
        };
    }
    SpaceFileRoute::External
}

impl Side {
    pub fn wants_file(&mut self, written: String, expanded: bool) {
        self.clicked = Some((written, expanded));
    }

    pub fn still_wants(&mut self, thread: ThreadId, written: &str) -> Option<bool> {
        let is_it = |(clicked, _): &mut (String, bool)| clicked == written;
        (self.thread == Some(thread))
            .then(|| self.clicked.take_if(is_it).map(|(_, expanded)| expanded))
            .flatten()
    }
}

impl Shell {
    pub(super) fn that_opens(&self, what: &str, cx: &App) -> Option<String> {
        let its = what_opens(&self.hub.read(cx).index, what).map(str::to_owned);
        its.or_else(|| {
            let tried = self.tried(cx)?;
            let opens = tried.tab.as_ref()?.opens.as_deref();
            (opens == Some(what)).then(|| tried.extension.clone())
        })
    }

    fn cant_open(&mut self, what: &str, cx: &mut Context<Self>) {
        if let Some(why) = self.why_no_views(cx) {
            return self.failed("Couldn't open that", &why, cx);
        }
        let state = &self.hub.read(cx).index.state;
        let all = state.about_each();
        let removed =
            all.filter(|(id, its)| !state.shows(id) && its.opens.as_deref() == Some(what));
        let removed: Vec<_> = removed.map(|(_, its)| its.name.clone()).collect();
        for name in removed {
            let how = "Add it in Settings, under Extensions.";
            self.failed(format!("{name} was removed"), how, cx);
        }
    }

    fn open_with(
        &mut self,
        what: &str,
        at: Value,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.that_opens(what, cx) else {
            return self.cant_open(what, cx);
        };
        self.open_tool_where(&id, at, expanded, window, cx);
    }

    pub(crate) fn open_changes(
        &mut self,
        path: &str,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = match path {
            "" => Value::Null,
            path => json!({"change": path}),
        };
        self.open_with(CHANGE, at, expanded, window, cx);
    }

    pub fn show_file(
        &mut self,
        opened: Opened,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match opened {
            Opened::Text { path, line } => {
                let at = match line {
                    Some(line) => json!({"file": path, "line": line}),
                    None => json!({"file": path}),
                };
                self.open_with(FILE, at, expanded, window, cx);
            }
            Opened::View {
                path,
                mime,
                kind: Kind::Picture,
                size,
            } if !expanded => {
                self.page
                    .update(cx, |page, _| page.look_at_file(path, mime, size));
            }
            Opened::View {
                path,
                mime,
                kind,
                size,
            } => {
                self.side
                    .file_meta
                    .insert(path.clone(), (mime.clone(), size));
                self.open_tab_where(Tab::file(&path, kind, Some(mime)), expanded, window, cx);
            }
            Opened::Saves { .. } => {}
        }
    }

    pub fn open_gallery(
        &mut self,
        items: Vec<GalleryItem>,
        at: usize,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if items.is_empty() {
            return;
        }
        if items.len() == 1 {
            match items.into_iter().next().unwrap() {
                GalleryItem::Block { at } => self.open_block(at, expanded, window, cx),
                GalleryItem::File { path, mime, bytes } => {
                    let mime = mime
                        .or_else(|| cards::mime_of(&path).map(str::to_owned))
                        .unwrap_or_else(|| "image/png".to_owned());
                    self.side
                        .file_meta
                        .insert(path.clone(), (mime.clone(), bytes.unwrap_or(0)));
                    self.open_tab_where(
                        Tab::file(&path, Kind::Picture, Some(mime)),
                        expanded,
                        window,
                        cx,
                    );
                }
            }
            return;
        }
        let key = Key::Gallery(items.clone());
        if let Some(thread) = self.side.thread {
            let id = CardId::new(thread, key.clone());
            if let Some(card) = self.cards.get_mut(&id) {
                card.open_at(json!(at), window, cx);
            } else {
                self.cards.put_saved(id, json!({ "at": at }));
            }
        }
        self.open_tab_where(Tab::gallery(items), expanded, window, cx);
    }

    pub fn open_from_page(
        &mut self,
        name: Opens,
        detail: &str,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match name {
            Opens::Thread => {
                if let Ok(thread) = detail.parse() {
                    self.go(At::Thread(thread), window, cx);
                }
            }
            Opens::Changes => self.open_changes(detail, expanded, window, cx),
            Opens::Page => self.open_page_where(detail, expanded, window, cx),
            Opens::File => {
                if let Some(thread) = self.side.thread {
                    if spaces::of_thread(&self.hub.read(cx).index, thread).is_some()
                        && self.open_space_file_route(detail, None, false, expanded, window, cx)
                    {
                        return;
                    }
                    self.open_file(thread, detail.to_owned(), expanded, window, cx);
                }
            }
            Opens::Attachment => {
                if let Some(at) = BlockRef::read(detail) {
                    self.open_block(at, expanded, window, cx);
                }
            }
            Opens::Resource => {
                if let Some((thread, at)) = self.side.thread.zip(BlockRef::read(detail)) {
                    self.open_resource(thread, at, expanded, window, cx);
                }
            }
            Opens::Artifact => {
                if let Ok(id) = detail.parse::<meh_proto::id::ArtifactId>() {
                    let tab = self
                        .hub
                        .read(cx)
                        .index
                        .artifacts
                        .get(&id)
                        .map(meh_client::tabs::Tab::artifact)
                        .unwrap_or_else(|| {
                            meh_client::tabs::Tab::new(
                                meh_client::tabs::Key::Artifact(id),
                                "Artifact",
                                "layout-grid",
                            )
                        });
                    self.open_tab_where(tab, expanded, window, cx);
                }
            }
        }
    }

    fn open_space_file_route(
        &mut self,
        path: &str,
        part: Option<&ReplyPart>,
        allow_legacy_bare_file: bool,
        expanded: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match route_space_file(path, part, allow_legacy_bare_file) {
            SpaceFileRoute::Brief { preview } => {
                self.open_space_document_at(
                    SpacePanel::Brief,
                    false,
                    preview,
                    expanded,
                    window,
                    cx,
                );
                true
            }
            SpaceFileRoute::Memory => {
                self.open_space_document(SpacePanel::Memory, false, expanded, window, cx);
                true
            }
            SpaceFileRoute::Files { path, lines } => {
                self.open_space_files_at(Some(path), lines, expanded, window, cx);
                true
            }
            SpaceFileRoute::External => false,
        }
    }

    pub fn open_reply_destination(
        &mut self,
        thread: ThreadId,
        destination: ReplyDestination,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match destination {
            ReplyDestination::Message { seq, words } => {
                self.go_and_find(thread, seq, words, window, cx);
            }
            ReplyDestination::Block { at, name, icon, .. } => {
                if self.at != At::Thread(thread) {
                    self.go(At::Thread(thread), window, cx);
                }
                self.open_block_named(
                    BlockRef {
                        seq: at.seq,
                        index: at.index,
                    },
                    name.as_deref(),
                    icon.as_deref(),
                    true,
                    window,
                    cx,
                );
            }
            ReplyDestination::File { path, part, .. } => {
                if self.at != At::Thread(thread) {
                    self.go(At::Thread(thread), window, cx);
                }
                if spaces::of_thread(&self.hub.read(cx).index, thread).is_some()
                    && self.open_space_file_route(&path, part.as_ref(), true, true, window, cx)
                {
                    return;
                }
                let line = reply_part_lines(part.as_ref()).map(|(from, _)| from);
                let is_plain_code =
                    files::viewed_kind(&path).is_none_or(|(kind, _)| matches!(kind, Kind::Code));
                let link = match line {
                    Some(line) if line > 0 && is_plain_code => {
                        format!("{path}:{line}")
                    }
                    _ => path,
                };
                self.open_file(thread, link, true, window, cx);
            }
            ReplyDestination::Artifact { id, name } => {
                if self.at != At::Thread(thread) {
                    self.go(At::Thread(thread), window, cx);
                }
                let tab = self
                    .hub
                    .read(cx)
                    .index
                    .artifacts
                    .get(&id)
                    .map(meh_client::tabs::Tab::artifact)
                    .unwrap_or_else(|| {
                        meh_client::tabs::Tab::new(
                            meh_client::tabs::Key::Artifact(id),
                            name.as_deref().unwrap_or("Artifact"),
                            "layout-grid",
                        )
                    });
                self.open_tab_where(tab, true, window, cx);
            }
            ReplyDestination::None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn space_file_routing_disambiguates_files_dir_and_preserves_lines() {
        assert_eq!(
            route_space_file("BRIEF.md", None, true),
            SpaceFileRoute::Brief { preview: false }
        );
        assert_eq!(
            route_space_file("AGENTS.md", None, true),
            SpaceFileRoute::Brief { preview: true }
        );
        assert_eq!(
            route_space_file("MEMORY.md", None, true),
            SpaceFileRoute::Memory
        );
        assert_eq!(
            route_space_file("files/MEMORY.md", None, true),
            SpaceFileRoute::Files {
                path: "MEMORY.md".into(),
                lines: None,
            }
        );
        assert_eq!(
            route_space_file("files/BRIEF.md", None, true),
            SpaceFileRoute::Files {
                path: "BRIEF.md".into(),
                lines: None,
            }
        );
        assert_eq!(
            route_space_file("files/notes.txt:12-18", None, true),
            SpaceFileRoute::Files {
                path: "notes.txt".into(),
                lines: Some((12, 18)),
            }
        );
        assert_eq!(
            route_space_file(
                "files/shopping.md",
                Some(&ReplyPart::Selection {
                    section: None,
                    from: Some(4),
                    to: Some(9),
                }),
                true
            ),
            SpaceFileRoute::Files {
                path: "shopping.md".into(),
                lines: Some((4, 9)),
            }
        );
        assert_eq!(
            route_space_file("shopping.md:7", None, true),
            SpaceFileRoute::Files {
                path: "shopping.md".into(),
                lines: Some((7, 7)),
            }
        );
        assert_eq!(
            route_space_file("/repo/src/main.rs:42", None, true),
            SpaceFileRoute::External
        );
        assert_eq!(
            route_space_file("../repo/src/main.rs:10", None, true),
            SpaceFileRoute::External
        );
        assert_eq!(
            route_space_file("CLAUDE.md", None, false),
            SpaceFileRoute::External
        );
        for rich in [
            "files/report.pdf",
            "files/dashboard.html",
            "files/metrics.csv",
            "files/diagram.svg",
            "files/photo.png",
            "files/demo.mp4",
            "files/export.zip",
        ] {
            assert_eq!(
                route_space_file(rich, None, false),
                SpaceFileRoute::External,
                "{rich} must fall through to open_file for rich viewers and downloads"
            );
        }
    }
}
