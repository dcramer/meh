use super::{
    line_scroll::{self, Line},
    reply_menu,
};
use crate::{
    theme::{AppTheme, MONO, mix},
    ui::{self, Holes, Ring as _, mono},
    ui_inspector::Named as _,
};
use gpui_kit::{
    base::{ElementExt as _, SelectableText, TextSelection},
    component::scroll::ScrollableElement as _,
    prelude::FluentBuilder as _,
    *,
};
use meh_client::{
    diff::{self, LineKind, ParsedDiff, Span},
    files,
    syntax::{self, Language, State as SyntaxState, Token, TokenKind},
    theme::{Colour, Syntax},
};
use meh_proto::{
    event::{ReplyPart, ReplyTo},
    excerpt,
};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque, hash_map::DefaultHasher},
    hash::{Hash as _, Hasher as _},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

pub(crate) const CANT_SHOW: &str = "Can't show this one. It may be a binary file.";
pub(crate) const NO_CHANGES: &str = "No changes to show.";
pub(crate) const INITIAL_LINES: usize = 400;
pub(crate) const LINE_CHUNK: usize = 1000;
pub(crate) const DIFF_LINE_HEIGHT: f32 = 21.;
const MONO_ADVANCE: f32 = 0.6;
pub(crate) const DIFF_MONO_CHAR_WIDTH: f32 =
    meh_client::sizes::TextSizes::DESKTOP.note * MONO_ADVANCE;
const CHUNK_LINES: usize = 256;
const DIFF_CACHE_LIMIT: usize = 256;
const DIFF_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
struct HighlightPalette {
    syntax: Syntax,
    text: Colour,
    added_word: Colour,
    removed_word: Colour,
}

impl HighlightPalette {
    fn of(look: &AppTheme) -> Self {
        Self {
            syntax: look.its.syntax,
            text: look.its.colours.text,
            added_word: look.its.colours.added_word,
            removed_word: look.its.colours.removed_word,
        }
    }
}

#[derive(Clone)]
pub(crate) struct PreparedLine {
    pub kind: LineKind,
    pub display: SharedString,
    pub old_label: SharedString,
    pub new_label: SharedString,
    pub highlights: Arc<[(Range<usize>, HighlightStyle)]>,
}

pub(crate) struct PreparedHunk {
    pub range_label: SharedString,
    pub context: SharedString,
    pub line_count: usize,
}

struct HunkCache {
    intraline_chunks: Vec<bool>,
    chunk_states: Vec<Option<(SyntaxState, SyntaxState)>>,
    state_frontier: usize,
    highlight_palette: Option<HighlightPalette>,
    chunks: Vec<Option<Vec<PreparedLine>>>,
}

impl HunkCache {
    fn new(line_count: usize) -> Self {
        let chunk_count = line_count.div_ceil(CHUNK_LINES);
        let mut chunk_states = vec![None; chunk_count + 1];
        if !chunk_states.is_empty() {
            chunk_states[0] = Some((SyntaxState::default(), SyntaxState::default()));
        }
        Self {
            intraline_chunks: vec![false; chunk_count],
            chunk_states,
            state_frontier: 0,
            highlight_palette: None,
            chunks: vec![None; chunk_count],
        }
    }
}

struct PreparedDiffInner {
    parsed: ParsedDiff,
    hunk_caches: Vec<HunkCache>,
}

pub(crate) type ReplyMenuHandler =
    Rc<dyn Fn(Point<Pixels>, ReplyTo, Option<(String, String)>, &mut Window, &mut App)>;

#[derive(Clone)]
pub(crate) struct ReplyMenuTarget {
    pub owner: EntityId,
    pub on_reply: ReplyMenuHandler,
}

pub(crate) struct PreparedDiff {
    inner: RefCell<PreparedDiffInner>,
    pub path: String,
    pub language: Language,
    pub added: u32,
    pub removed: u32,
    pub is_binary: bool,
    pub is_empty: bool,
    pub has_raw_text: bool,
    pub num_width: Pixels,
    pub max_line_chars: usize,
    pub total_lines: usize,
    pub hunks: Vec<PreparedHunk>,
    pub approx_bytes: usize,
}

impl PreparedDiff {
    pub(crate) fn new(path: &str, text: &str) -> Self {
        let parsed = diff::parse_lines(text);
        let language = Language::from_path(path);
        let digits = parsed.max_line_number().max(99).to_string().len();
        let num_width = px((digits as f32 * 7. + 10.).max(34.));
        let added = parsed.added;
        let removed = parsed.removed;
        let is_binary = parsed.is_binary;
        let is_empty = parsed.is_empty();
        let has_raw_text = !text.trim().is_empty();
        let max_line_chars = parsed.max_line_chars();
        let total_lines = parsed.total_lines();
        let hunks: Vec<PreparedHunk> = parsed
            .hunks
            .iter()
            .map(|hunk| PreparedHunk {
                range_label: SharedString::from(hunk.range_label()),
                context: SharedString::from(hunk.context.clone()),
                line_count: hunk.lines.len(),
            })
            .collect();
        let hunk_caches: Vec<HunkCache> = parsed
            .hunks
            .iter()
            .map(|hunk| HunkCache::new(hunk.lines.len()))
            .collect();
        let approx_bytes = text.len()
            + total_lines * std::mem::size_of::<diff::DiffLine>()
            + hunks.len() * std::mem::size_of::<PreparedHunk>();
        Self {
            inner: RefCell::new(PreparedDiffInner {
                parsed,
                hunk_caches,
            }),
            path: path.to_owned(),
            language,
            added,
            removed,
            is_binary,
            is_empty,
            has_raw_text,
            num_width,
            max_line_chars,
            total_lines,
            hunks,
            approx_bytes,
        }
    }

    pub(crate) fn empty_message(&self) -> &'static str {
        if self.is_binary || self.has_raw_text {
            CANT_SHOW
        } else {
            NO_CHANGES
        }
    }

    pub(crate) fn build_reply(
        &self,
        selected: &str,
        clicked_hunk: usize,
        clicked_line: usize,
    ) -> Option<(ReplyTo, Option<(String, String)>)> {
        if self.path.is_empty() {
            return None;
        }
        let name = files::name_of(&self.path);
        let inner = self.inner.borrow();
        let clicked = inner
            .parsed
            .hunks
            .get(clicked_hunk)
            .and_then(|hunk| hunk.lines.get(clicked_line));
        let clicked_num = clicked.and_then(|l| l.new_number.or(l.old_number));
        let trimmed_sel = selected.trim();
        if !trimmed_sel.is_empty() {
            let mut all_lines: Vec<(&str, Option<u32>)> = Vec::new();
            let mut clicked_flat: Option<u32> = None;
            for (hi, hunk) in inner.parsed.hunks.iter().enumerate() {
                for (li, line) in hunk.lines.iter().enumerate() {
                    if hi == clicked_hunk && li == clicked_line {
                        clicked_flat = Some(all_lines.len() as u32 + 1);
                    }
                    all_lines.push((line.text.as_str(), line.new_number.or(line.old_number)));
                }
            }
            let raw_texts: Vec<&str> = all_lines.iter().map(|(text, _)| *text).collect();
            if let Some((start_ix, end_ix)) =
                reply_menu::selection_line_range(&raw_texts, selected, clicked_flat)
                && clicked_flat.is_none_or(|clicked| clicked >= start_ix && clicked <= end_ix)
            {
                let slice = &all_lines
                    [(start_ix as usize).saturating_sub(1)..(end_ix as usize).min(all_lines.len())];
                let (from, to) = slice
                    .iter()
                    .find_map(|(_, num)| *num)
                    .map(|first| {
                        let last = slice
                            .iter()
                            .rev()
                            .find_map(|(_, num)| *num)
                            .unwrap_or(first);
                        (Some(first.min(last)), Some(first.max(last)))
                    })
                    .unwrap_or((clicked_num, clicked_num));
                let reply_excerpt =
                    excerpt::reply_selection(trimmed_sel).unwrap_or_else(|| trimmed_sel.to_owned());
                let reply = ReplyTo::file(
                    self.path.clone(),
                    name,
                    Some(ReplyPart::Selection {
                        section: None,
                        from,
                        to,
                    }),
                    reply_excerpt,
                );
                return Some((reply, Some(("Copy".to_owned(), selected.to_owned()))));
            }
        }

        let line = clicked?;
        let line_text = line.text.trim();
        let reply_excerpt = excerpt::reply_selection(line_text).unwrap_or_default();
        let part = clicked_num.map(|num| ReplyPart::Lines { from: num, to: num });
        let copy = (!line_text.is_empty()).then(|| ("Copy line".to_owned(), line.text.clone()));
        let reply = ReplyTo::file(self.path.clone(), name, part, reply_excerpt);
        Some((reply, copy))
    }

    pub(crate) fn gutter_width(&self) -> Pixels {
        px(3.) + self.num_width * 2. + px(18.) + px(14.)
    }

    pub(crate) fn line(&self, hunk_idx: usize, line_idx: usize, look: &AppTheme) -> PreparedLine {
        let palette = HighlightPalette::of(look);
        let chunk_idx = line_idx / CHUNK_LINES;
        let offset = line_idx % CHUNK_LINES;

        let mut inner = self.inner.borrow_mut();
        let inner = &mut *inner;
        let cache = &mut inner.hunk_caches[hunk_idx];
        if cache.highlight_palette != Some(palette) {
            cache.chunks.fill(None);
            cache.highlight_palette = Some(palette);
        }
        if let Some(chunk) = &cache.chunks[chunk_idx] {
            return chunk[offset].clone();
        }

        let hunk = &mut inner.parsed.hunks[hunk_idx];
        let chunk_start = chunk_idx * CHUNK_LINES;
        let chunk_end = (chunk_start + CHUNK_LINES).min(hunk.lines.len());

        if !cache.intraline_chunks[chunk_idx] {
            diff::annotate_intraline_range(&mut hunk.lines, chunk_start..chunk_end);
            cache.intraline_chunks[chunk_idx] = true;
        }

        while cache.state_frontier < chunk_idx {
            let cur = cache.state_frontier;
            let (mut old_state, mut new_state) = cache.chunk_states[cur].unwrap_or_default();
            let start = cur * CHUNK_LINES;
            let end = (start + CHUNK_LINES).min(hunk.lines.len());
            for line in &hunk.lines[start..end] {
                advance_diff_line_state(self.language, line, &mut old_state, &mut new_state);
            }
            cache.state_frontier = cur + 1;
            cache.chunk_states[cache.state_frontier] = Some((old_state, new_state));
        }

        let (mut old_state, mut new_state) = cache.chunk_states[chunk_idx].unwrap_or_default();
        let mut built = Vec::with_capacity(chunk_end - chunk_start);
        for line in &hunk.lines[chunk_start..chunk_end] {
            let tokens = highlight_diff_line(self.language, line, &mut old_state, &mut new_state);
            let word_bg = match line.kind {
                LineKind::Added => Some(look.added_word),
                LineKind::Removed => Some(look.removed_word),
                LineKind::Context => None,
            };
            let highlights =
                merge_highlights(line.text.len(), &tokens, &line.changed, word_bg, look);
            let display = if line.text.is_empty() {
                SharedString::new_static(" ")
            } else {
                SharedString::from(line.text.clone())
            };
            let old_label = line
                .old_number
                .map(|n| SharedString::from(n.to_string()))
                .unwrap_or_default();
            let new_label = line
                .new_number
                .map(|n| SharedString::from(n.to_string()))
                .unwrap_or_default();
            built.push(PreparedLine {
                kind: line.kind,
                display,
                old_label,
                new_label,
                highlights: Arc::from(highlights),
            });
        }

        if chunk_idx == cache.state_frontier && chunk_idx + 1 < cache.chunk_states.len() {
            cache.state_frontier = chunk_idx + 1;
            cache.chunk_states[cache.state_frontier] = Some((old_state, new_state));
        }

        let result = built[offset].clone();
        cache.chunks[chunk_idx] = Some(built);
        result
    }
}

fn advance_diff_line_state(
    language: Language,
    line: &diff::DiffLine,
    old_state: &mut SyntaxState,
    new_state: &mut SyntaxState,
) {
    match line.kind {
        LineKind::Removed => syntax::advance_state(language, &line.text, old_state),
        LineKind::Added => syntax::advance_state(language, &line.text, new_state),
        LineKind::Context => {
            syntax::advance_state(language, &line.text, new_state);
            *old_state = *new_state;
        }
    }
}

fn highlight_diff_line(
    language: Language,
    line: &diff::DiffLine,
    old_state: &mut SyntaxState,
    new_state: &mut SyntaxState,
) -> Vec<Token> {
    match line.kind {
        LineKind::Removed => syntax::highlight_line(language, &line.text, old_state),
        LineKind::Added => syntax::highlight_line(language, &line.text, new_state),
        LineKind::Context => {
            let tokens = syntax::highlight_line(language, &line.text, new_state);
            *old_state = *new_state;
            tokens
        }
    }
}

struct CachedDiff {
    path: String,
    text: String,
    prepared: Rc<PreparedDiff>,
}

#[derive(Default)]
struct DiffCache {
    entries: HashMap<u64, CachedDiff>,
    order: VecDeque<u64>,
    bytes: usize,
}

impl DiffCache {
    fn touch(&mut self, key: u64) {
        if self.order.back() == Some(&key) {
            return;
        }
        if let Some(pos) = self.order.iter().position(|existing| *existing == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key);
    }

    fn evict(&mut self) {
        while (self.entries.len() > DIFF_CACHE_LIMIT || self.bytes > DIFF_CACHE_MAX_BYTES)
            && self.entries.len() > 1
        {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest) {
                self.bytes = self
                    .bytes
                    .saturating_sub(removed.prepared.approx_bytes + removed.text.len());
            }
        }
    }

    fn get_or_insert(&mut self, path: &str, text: &str) -> Rc<PreparedDiff> {
        let mut hasher = DefaultHasher::new();
        path.hash(&mut hasher);
        text.hash(&mut hasher);
        let key = hasher.finish();

        if let Some(entry) = self.entries.get(&key)
            && entry.path == path
            && entry.text == text
        {
            let prepared = entry.prepared.clone();
            self.touch(key);
            return prepared;
        }

        if let Some(old) = self.entries.remove(&key) {
            self.bytes = self
                .bytes
                .saturating_sub(old.prepared.approx_bytes + old.text.len());
        }

        let prepared = Rc::new(PreparedDiff::new(path, text));
        self.bytes = self
            .bytes
            .saturating_add(prepared.approx_bytes + text.len());
        self.entries.insert(
            key,
            CachedDiff {
                path: path.to_owned(),
                text: text.to_owned(),
                prepared: prepared.clone(),
            },
        );
        self.touch(key);
        self.evict();
        prepared
    }
}

thread_local! {
    static PREPARED_DIFFS: RefCell<DiffCache> = RefCell::new(DiffCache::default());
}

pub(crate) fn prepared_diff(path: &str, text: &str) -> Rc<PreparedDiff> {
    PREPARED_DIFFS.with(|cache| cache.borrow_mut().get_or_insert(path, text))
}

pub(crate) type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

pub(crate) struct FileHeader<'a> {
    pub id: SharedString,
    pub path: &'a str,
    pub counts: Option<(u32, u32)>,
    pub unfolded: Option<bool>,
    pub wrap: Option<(bool, ClickHandler)>,
    pub on_open_file: Option<ClickHandler>,
    pub on_toggle: Option<ClickHandler>,
    pub in_list: bool,
    pub holes: &'a Holes,
}

pub(crate) struct StandaloneDiff<'a> {
    pub path: &'a str,
    pub text: &'a str,
    pub key: &'a str,
    pub wrap: bool,
    pub limit: usize,
    pub on_toggle_wrap: ClickHandler,
    pub on_open_file: Option<ClickHandler>,
    pub on_show_more: ClickHandler,
    pub on_reply: Option<ReplyMenuTarget>,
    pub holes: &'a Holes,
}

pub(crate) fn tool_pill(
    id: SharedString,
    label: &'static str,
    name: impl Into<SharedString>,
    active: bool,
    look: &AppTheme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .named(name)
        .tab_index(0)
        .cursor_pointer()
        .flex_none()
        .px(px(7.))
        .py(px(3.))
        .rounded(ui::corner::CONTROL)
        .text_size(ui::text::NOTE)
        .line_height(px(15.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if active { look.text } else { look.quiet })
        .when(active, |pill| pill.bg(look.raise_2))
        .hover(|pill| {
            pill.bg(if active { look.raise_2 } else { look.raise })
                .text_color(look.text)
        })
        .ring(look.focus)
        .on_click(on_click)
        .child(label)
}

pub(crate) fn file_card_header(header: FileHeader<'_>, look: &AppTheme) -> Stateful<Div> {
    let FileHeader {
        id,
        path,
        counts,
        unfolded,
        wrap,
        on_open_file,
        on_toggle,
        in_list,
        holes,
    } = header;
    let (dir, name) = split_path(path);
    let path_label = div()
        .id(SharedString::from(format!("{id}-path")))
        .flex()
        .items_center()
        .flex_1()
        .min_w_0()
        .font_family(MONO)
        .text_size(ui::text::NOTE)
        .line_height(px(18.))
        .map(|el| {
            if in_list {
                el.tooltip(ui::tip_in_list(path.to_owned(), holes))
            } else {
                el.tooltip(ui::tip(path.to_owned(), holes))
            }
        })
        .when(!dir.is_empty(), |row| {
            row.child(
                div()
                    .flex_shrink(1.)
                    .min_w_0()
                    .truncate()
                    .text_color(look.quiet)
                    .child(dir.to_owned()),
            )
        })
        .child(
            div()
                .flex_none()
                .max_w_full()
                .truncate()
                .text_color(look.text)
                .font_weight(FontWeight::MEDIUM)
                .child(name.to_owned()),
        );
    let open_name = format!("Open {path}");
    let head = div()
        .id(id.clone())
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(12.))
        .py(px(8.))
        .bg(look.raise)
        .children(unfolded.map(|is_open| {
            let icon = if is_open {
                "chevron-down"
            } else {
                "chevron-right"
            };
            ui::icon(icon)
                .size(px(13.))
                .flex_none()
                .text_color(look.quiet)
        }))
        .child(path_label)
        .when_some(counts, |head, (added, removed)| {
            head.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .font_family(MONO)
                    .font_features(ui::even_digits())
                    .text_size(ui::text::NOTE)
                    .child(div().text_color(look.added).child(format!("+{added}")))
                    .child(div().text_color(look.removed).child(format!("−{removed}"))),
            )
        })
        .when_some(wrap, |head, (is_wrapped, on_toggle_wrap)| {
            head.child(tool_pill(
                SharedString::from(format!("{id}-wrap")),
                "Wrap",
                "Wrap",
                is_wrapped,
                look,
                move |event, window, cx| {
                    cx.stop_propagation();
                    on_toggle_wrap(event, window, cx);
                },
            ))
        })
        .when_some(on_open_file, |head, on_open| {
            head.child(tool_pill(
                SharedString::from(format!("{id}-open")),
                "Open",
                open_name.clone(),
                false,
                look,
                move |event, window, cx| {
                    cx.stop_propagation();
                    on_open(event, window, cx);
                },
            ))
        });

    match on_toggle {
        Some(on_toggle) => head
            .role(Role::Button)
            .named(path.to_owned())
            .when_some(unfolded, |head, is_open| head.aria_expanded(is_open))
            .tab_index(0)
            .cursor_pointer()
            .hover(|style| style.bg(look.raise_2))
            .ring(look.focus)
            .on_click(move |event, window, cx| on_toggle(event, window, cx)),
        None => head,
    }
}

pub(crate) fn render_hunk_header(
    diff: &PreparedDiff,
    hunk_idx: usize,
    ctx_id: ElementId,
    is_first_hunk: bool,
    in_list: bool,
    holes: &Holes,
    look: &AppTheme,
) -> Div {
    let hunk = &diff.hunks[hunk_idx];
    let hunk_bg = mix(look.panel, look.raise, 0.45);
    div()
        .flex()
        .flex_col()
        .w_full()
        .bg(look.panel)
        .when(!is_first_hunk, |section| section.pt(px(2.)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(12.))
                .py(px(5.))
                .bg(hunk_bg)
                .font_family(MONO)
                .text_size(ui::text::FINE)
                .line_height(px(18.))
                .child(
                    div()
                        .flex_none()
                        .font_features(ui::even_digits())
                        .text_color(look.quiet)
                        .child(hunk.range_label.clone()),
                )
                .when(!hunk.context.is_empty(), |bar| {
                    let context = hunk.context.clone();
                    bar.child(
                        div()
                            .id(ctx_id)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(look.faint)
                            .map(|el| {
                                if in_list {
                                    el.tooltip(ui::tip_in_list(context.clone(), holes))
                                } else {
                                    el.tooltip(ui::tip(context.clone(), holes))
                                }
                            })
                            .child(context),
                    )
                }),
        )
}

#[cfg(test)]
pub(crate) static RENDERED_DIFF_LINES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[expect(clippy::too_many_arguments, reason = "internal render helper")]
pub(crate) fn render_diff_line(
    diff: &PreparedDiff,
    hunk_idx: usize,
    line_idx: usize,
    line_id: ElementId,
    doc_order: u64,
    wrap: bool,
    scroll_x: Pixels,
    look: &AppTheme,
) -> Div {
    #[cfg(test)]
    RENDERED_DIFF_LINES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let line = diff.line(hunk_idx, line_idx, look);
    let (row_bg, accent, sign, base_color) = match line.kind {
        LineKind::Added => (look.added_row, Some(look.added), "+", look.text),
        LineKind::Removed => (look.removed_row, Some(look.removed), "−", look.text),
        LineKind::Context => (look.panel, None, "", look.code),
    };
    let old_color = if line.kind == LineKind::Removed {
        look.removed
    } else {
        look.faint
    };
    let new_color = if line.kind == LineKind::Added {
        look.added
    } else {
        look.faint
    };
    let old_opacity = if line.kind == LineKind::Removed {
        0.85
    } else {
        0.6
    };
    let new_opacity = if line.kind == LineKind::Added {
        0.85
    } else {
        0.6
    };

    let selectable = SelectableText::new(line_id, line.display)
        .document_order(doc_order)
        .highlights(line.highlights.iter().cloned());

    let code_cell = if wrap {
        div()
            .flex_1()
            .min_w_0()
            .pl(px(2.))
            .font_family(MONO)
            .text_size(ui::text::NOTE)
            .line_height(px(DIFF_LINE_HEIGHT))
            .text_color(base_color)
            .child(selectable)
    } else {
        div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .pl(px(2.))
            .font_family(MONO)
            .text_size(ui::text::NOTE)
            .line_height(px(DIFF_LINE_HEIGHT))
            .text_color(base_color)
            .child(
                div()
                    .whitespace_nowrap()
                    .when(scroll_x > px(0.), |el| el.ml(-scroll_x))
                    .child(selectable),
            )
    };

    div()
        .flex()
        .items_stretch()
        .w_full()
        .pr(px(12.))
        .bg(row_bg)
        .child(
            div()
                .flex_none()
                .w(px(3.))
                .when_some(accent, |bar, color| bar.bg(color)),
        )
        .child(
            div()
                .flex_none()
                .w(diff.num_width)
                .pr(px(8.))
                .font_family(MONO)
                .font_features(ui::even_digits())
                .text_size(ui::text::FINE)
                .line_height(px(DIFF_LINE_HEIGHT))
                .text_right()
                .text_color(old_color)
                .opacity(old_opacity)
                .child(line.old_label),
        )
        .child(
            div()
                .flex_none()
                .w(diff.num_width)
                .pr(px(8.))
                .font_family(MONO)
                .font_features(ui::even_digits())
                .text_size(ui::text::FINE)
                .line_height(px(DIFF_LINE_HEIGHT))
                .text_right()
                .text_color(new_color)
                .opacity(new_opacity)
                .child(line.new_label),
        )
        .child(
            div()
                .flex_none()
                .w(px(18.))
                .font_family(MONO)
                .text_size(ui::text::NOTE)
                .line_height(px(DIFF_LINE_HEIGHT))
                .font_weight(FontWeight::SEMIBOLD)
                .text_center()
                .when_some(accent, |cell, color| cell.text_color(color))
                .child(sign),
        )
        .child(code_cell)
}

pub(crate) struct DiffBody<'a> {
    pub path: &'a str,
    pub text: &'a str,
    pub key: &'a str,
    pub wrap: bool,
    pub limit: usize,
    pub on_show_more: ClickHandler,
    pub on_reply: Option<ReplyMenuTarget>,
    pub holes: &'a Holes,
}

pub(crate) fn diff_body(body: DiffBody<'_>, look: &AppTheme) -> AnyElement {
    let prepared = prepared_diff(body.path, body.text);
    render_prepared_diff(
        &prepared,
        body.key,
        body.wrap,
        body.limit,
        body.on_show_more,
        body.on_reply,
        body.holes,
        look,
    )
}

pub(crate) fn diff(spec: StandaloneDiff<'_>, look: &AppTheme) -> AnyElement {
    let StandaloneDiff {
        path,
        text,
        key,
        wrap,
        limit,
        on_toggle_wrap,
        on_open_file,
        on_show_more,
        on_reply,
        holes,
    } = spec;
    let prepared = prepared_diff(path, text);
    let counts = (!prepared.is_empty).then_some((prepared.added, prepared.removed));
    let header = file_card_header(
        FileHeader {
            id: SharedString::from(format!("diff-head-{key}")),
            path,
            counts,
            unfolded: None,
            wrap: Some((wrap, on_toggle_wrap)),
            on_open_file,
            on_toggle: None,
            in_list: false,
            holes,
        },
        look,
    );
    let body = render_prepared_diff(
        &prepared,
        key,
        wrap,
        limit,
        on_show_more,
        on_reply,
        holes,
        look,
    );
    div()
        .id(SharedString::from(format!("diff-card-{key}")))
        .flex()
        .flex_col()
        .rounded(ui::corner::CARD)
        .overflow_hidden()
        .bg(look.panel)
        .child(header)
        .child(body)
        .into_any_element()
}

#[expect(clippy::too_many_arguments, reason = "internal render helper")]
fn render_prepared_diff(
    prepared: &Rc<PreparedDiff>,
    key: &str,
    wrap: bool,
    limit: usize,
    on_show_more: ClickHandler,
    on_reply: Option<ReplyMenuTarget>,
    holes: &Holes,
    look: &AppTheme,
) -> AnyElement {
    if prepared.is_empty {
        return div()
            .px(px(12.))
            .py(px(10.))
            .text_size(ui::text::CONTROL)
            .text_color(look.quiet)
            .child(prepared.empty_message())
            .into_any_element();
    }

    let mut shown = 0_usize;
    let mut order = 0_u64;
    let mut hunks = Vec::new();

    for (hunk_idx, hunk) in prepared.hunks.iter().enumerate() {
        if shown >= limit {
            break;
        }
        let ctx_id = ElementId::Name(SharedString::from(format!("hunk-ctx-{key}-{hunk_idx}")));
        let hunk_header = render_hunk_header(
            prepared,
            hunk_idx,
            ctx_id,
            hunk_idx == 0,
            false,
            holes,
            look,
        );

        let take = hunk.line_count.min(limit - shown);
        let mut line_rows = Vec::with_capacity(take);
        for line_idx in 0..take {
            shown += 1;
            order += 1;
            let line_id = ElementId::Name(SharedString::from(format!(
                "dl-{key}-{hunk_idx}-{line_idx}"
            )));
            let row = if wrap {
                render_diff_line(
                    prepared,
                    hunk_idx,
                    line_idx,
                    line_id,
                    order,
                    true,
                    px(0.),
                    look,
                )
            } else {
                render_unwrapped_inline_line(prepared, hunk_idx, line_idx, line_id, order, look)
            }
            .when_some(on_reply.clone(), |row, target| {
                let left_path = prepared.path.clone();
                let left_owner = target.owner;
                let prepared = prepared.clone();
                row.on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    reply_menu::set_active_code_selection(left_owner, &left_path, cx);
                })
                .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                    let selected =
                        if reply_menu::is_active_code_selection(target.owner, &prepared.path, cx) {
                            TextSelection::selected_text(window, cx)
                        } else {
                            String::new()
                        };
                    if let Some((reply_to, copy)) =
                        prepared.build_reply(&selected, hunk_idx, line_idx)
                    {
                        window.prevent_default();
                        cx.stop_propagation();
                        (target.on_reply)(event.position, reply_to, copy, window, cx);
                    }
                })
            });
            line_rows.push(row);
        }

        let lines_col = div().flex().flex_col().py(px(4.)).children(line_rows);
        let lines_area: AnyElement = if wrap {
            lines_col.into_any_element()
        } else {
            div()
                .id(SharedString::from(format!("diff-x-{key}-{hunk_idx}")))
                .w_full()
                .overflow_x_scrollbar()
                .child(lines_col.min_w_full())
                .into_any_element()
        };

        hunks.push(div().flex().flex_col().child(hunk_header).child(lines_area));
    }

    let remaining = prepared.total_lines.saturating_sub(shown);
    let more_label = if remaining > LINE_CHUNK {
        format!("Show {LINE_CHUNK} more lines ({remaining} left)")
    } else {
        format!("Show {remaining} more lines")
    };
    div()
        .flex()
        .flex_col()
        .children(hunks)
        .when(remaining > 0, |body| {
            body.child(
                div()
                    .id(SharedString::from(format!("diff-more-{key}")))
                    .role(Role::Button)
                    .named(more_label.clone())
                    .tab_index(0)
                    .cursor_pointer()
                    .px(px(12.))
                    .py(px(8.))
                    .bg(look.raise)
                    .hover(|btn| btn.bg(look.raise_2).text_color(look.text))
                    .ring(look.focus)
                    .text_size(ui::text::NOTE)
                    .text_color(look.quiet)
                    .text_center()
                    .child(more_label)
                    .on_click(move |event, window, cx| on_show_more(event, window, cx)),
            )
        })
        .contain_text_selection(SharedString::from(format!("diff-sel-{key}")))
        .into_any_element()
}

fn render_unwrapped_inline_line(
    diff: &PreparedDiff,
    hunk_idx: usize,
    line_idx: usize,
    line_id: ElementId,
    doc_order: u64,
    look: &AppTheme,
) -> Div {
    let line = diff.line(hunk_idx, line_idx, look);
    let (row_bg, accent, sign, base_color) = match line.kind {
        LineKind::Added => (look.added_row, Some(look.added), "+", look.text),
        LineKind::Removed => (look.removed_row, Some(look.removed), "−", look.text),
        LineKind::Context => (look.panel, None, "", look.code),
    };
    let old_color = if line.kind == LineKind::Removed {
        look.removed
    } else {
        look.faint
    };
    let new_color = if line.kind == LineKind::Added {
        look.added
    } else {
        look.faint
    };
    let old_opacity = if line.kind == LineKind::Removed {
        0.85
    } else {
        0.6
    };
    let new_opacity = if line.kind == LineKind::Added {
        0.85
    } else {
        0.6
    };
    div()
        .flex()
        .items_stretch()
        .w_full()
        .pr(px(12.))
        .bg(row_bg)
        .child(
            div()
                .flex_none()
                .w(px(3.))
                .when_some(accent, |bar, color| bar.bg(color)),
        )
        .child(
            div()
                .flex_none()
                .w(diff.num_width)
                .pr(px(8.))
                .font_family(MONO)
                .font_features(ui::even_digits())
                .text_size(ui::text::FINE)
                .line_height(px(DIFF_LINE_HEIGHT))
                .text_right()
                .text_color(old_color)
                .opacity(old_opacity)
                .child(line.old_label),
        )
        .child(
            div()
                .flex_none()
                .w(diff.num_width)
                .pr(px(8.))
                .font_family(MONO)
                .font_features(ui::even_digits())
                .text_size(ui::text::FINE)
                .line_height(px(DIFF_LINE_HEIGHT))
                .text_right()
                .text_color(new_color)
                .opacity(new_opacity)
                .child(line.new_label),
        )
        .child(
            div()
                .flex_none()
                .w(px(18.))
                .font_family(MONO)
                .text_size(ui::text::NOTE)
                .line_height(px(DIFF_LINE_HEIGHT))
                .font_weight(FontWeight::SEMIBOLD)
                .text_center()
                .when_some(accent, |cell, color| cell.text_color(color))
                .child(sign),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pl(px(2.))
                .font_family(MONO)
                .text_size(ui::text::NOTE)
                .line_height(px(DIFF_LINE_HEIGHT))
                .text_color(base_color)
                .whitespace_nowrap()
                .child(
                    SelectableText::new(line_id, line.display)
                        .document_order(doc_order)
                        .highlights(line.highlights.iter().cloned()),
                ),
        )
}

fn split_path(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        Some(slash) => (&path[..=slash], &path[slash + 1..]),
        None => ("", path),
    }
}

fn token_color(kind: TokenKind, look: &AppTheme) -> Rgba {
    match kind {
        TokenKind::Keyword => look.syntax.keyword,
        TokenKind::String => look.syntax.string,
        TokenKind::Comment => look.syntax.comment,
        TokenKind::Number | TokenKind::Key => look.syntax.number,
        TokenKind::Type | TokenKind::Code => look.syntax.type_name,
    }
}

fn merge_highlights(
    len: usize,
    tokens: &[Token],
    changed: &[Span],
    word_bg: Option<Rgba>,
    look: &AppTheme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if len == 0 || (tokens.is_empty() && changed.is_empty()) {
        return Vec::new();
    }
    let Some(bg) = word_bg.filter(|_| !changed.is_empty()) else {
        return tokens
            .iter()
            .filter(|token| token.start < token.end && token.end <= len)
            .map(|token| {
                (
                    token.start..token.end,
                    HighlightStyle::color(token_color(token.kind, look).into()),
                )
            })
            .collect();
    };

    let changed_style = HighlightStyle {
        color: Some(look.text.into()),
        background_color: Some(bg.into()),
        ..Default::default()
    };

    let mut out = Vec::with_capacity(tokens.len() + changed.len() * 2);
    let mut ti = 0;
    let mut ci = 0;
    let mut pos = 0;

    while ti < tokens.len() || ci < changed.len() {
        while ti < tokens.len() {
            let t = tokens[ti];
            if t.start >= t.end || t.end > len || t.end <= pos {
                ti += 1;
            } else {
                break;
            }
        }
        while ci < changed.len() {
            let c = changed[ci];
            if c.start >= c.end || c.end > len || c.end <= pos {
                ci += 1;
            } else {
                break;
            }
        }

        match (tokens.get(ti), changed.get(ci)) {
            (Some(t), Some(c)) => {
                let t_start = t.start.max(pos);
                let c_start = c.start.max(pos);
                if c_start <= t_start {
                    if c_start < c.end {
                        out.push((c_start..c.end, changed_style));
                        pos = c.end;
                    }
                    ci += 1;
                } else {
                    let seg_end = t.end.min(c_start);
                    if t_start < seg_end {
                        out.push((
                            t_start..seg_end,
                            HighlightStyle::color(token_color(t.kind, look).into()),
                        ));
                        pos = seg_end;
                    }
                    if seg_end == t.end {
                        ti += 1;
                    }
                }
            }
            (None, Some(c)) => {
                let c_start = c.start.max(pos);
                if c_start < c.end {
                    out.push((c_start..c.end, changed_style));
                    pos = c.end;
                }
                ci += 1;
            }
            (Some(t), None) => {
                let t_start = t.start.max(pos);
                if t_start < t.end {
                    out.push((
                        t_start..t.end,
                        HighlightStyle::color(token_color(t.kind, look).into()),
                    ));
                    pos = t.end;
                }
                ti += 1;
            }
            (None, None) => break,
        }
    }

    out
}

pub(super) fn code(
    path: &str,
    show_header: bool,
    text: &str,
    line: Option<(u32, Option<(&Line, &ScrollHandle)>)>,
    key: &str,
    on_reply: Option<ReplyMenuTarget>,
    look: &AppTheme,
) -> AnyElement {
    let marked = line.map(|(line, _)| line as usize);
    let lines: Vec<_> = text
        .lines()
        .zip(1..)
        .map(|(line, number)| {
            let is_marked = Some(number) == marked;
            let (back, front) = match is_marked {
                true => (Some(look.raise_2), look.text),
                false => (None, look.code),
            };
            let expanded = line.replace('\t', "    ");
            let display = if expanded.is_empty() {
                SharedString::new_static(" ")
            } else {
                SharedString::from(expanded)
            };
            (display, line.to_owned(), back, front)
        })
        .collect();
    let shown = line.and_then(|(_, shown)| shown);
    let goes = shown.and_then(|(line, panel)| line.brings_into_view(lines.len(), panel));
    let list = line_list(key, path, lines, on_reply)
        .when_some(shown, |list, (line, _)| list.track_scroll(&line.list));
    code_box(show_header.then_some(path), key, look)
        .child(div().relative().children(goes).child(list))
        .contain_text_selection(SharedString::from(format!("code-sel-{key}")))
        .into_any_element()
}

fn code_box(path: Option<&str>, key: &str, look: &AppTheme) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("code-{key}")))
        .flex()
        .flex_col()
        .mx(px(-16.))
        .children(path.map(|path| {
            mono(path.to_owned())
                .px(px(16.))
                .pb(px(8.))
                .text_color(look.quiet)
        }))
}

fn line_list(
    key: &str,
    path: &str,
    lines: Vec<(SharedString, String, Option<Rgba>, Rgba)>,
    on_reply: Option<ReplyMenuTarget>,
) -> UniformList {
    let count = lines.len();
    let longest = longest(lines.iter().map(|(text, ..)| text.as_ref()));
    let lines = Rc::new(lines);
    let reply_path = Rc::new(path.to_owned());
    let key_owned = Rc::new(key.to_owned());
    let height = px((count as f32 * line_scroll::HEIGHT).min(2400.));
    uniform_list(
        SharedString::from(format!("lines-{key}")),
        count,
        move |range, _, _| {
            range
                .map(|at| {
                    let (display, _, back, front) = &lines[at];
                    let line_id = ElementId::Name(SharedString::from(format!(
                        "code-line-{}-{at}",
                        key_owned
                    )));
                    let selectable =
                        SelectableText::new(line_id, display.clone()).document_order(at as u64 + 1);
                    div()
                        .h(px(line_scroll::HEIGHT))
                        .line_height(px(line_scroll::HEIGHT))
                        .px(px(16.))
                        .whitespace_nowrap()
                        .font_family(MONO)
                        .text_size(ui::text::NOTE)
                        .text_color(*front)
                        .when_some(*back, |line, back| line.bg(back))
                        .child(selectable)
                        .when_some(on_reply.clone(), |row, target| {
                            let lines = lines.clone();
                            let left_path = reply_path.clone();
                            let left_owner = target.owner;
                            let reply_path = reply_path.clone();
                            row.on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                reply_menu::set_active_code_selection(left_owner, &left_path, cx);
                            })
                            .on_mouse_down(
                                MouseButton::Right,
                                move |event, window, cx| {
                                    let selected = if reply_menu::is_active_code_selection(
                                        target.owner,
                                        &reply_path,
                                        cx,
                                    ) {
                                        TextSelection::selected_text(window, cx)
                                    } else {
                                        String::new()
                                    };
                                    let raw_lines: Vec<&str> =
                                        lines.iter().map(|(_, raw, ..)| raw.as_str()).collect();
                                    let clicked = lines
                                        .get(at)
                                        .map(|(_, raw, ..)| (at as u32 + 1, raw.as_str()));
                                    if let Some((reply_to, copy)) = reply_menu::build_code_reply(
                                        &reply_path,
                                        &raw_lines,
                                        &selected,
                                        clicked,
                                    ) {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        (target.on_reply)(
                                            event.position,
                                            reply_to,
                                            copy,
                                            window,
                                            cx,
                                        );
                                    }
                                },
                            )
                        })
                })
                .collect()
        },
    )
    .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
    .with_width_from_item(longest)
    .h(height)
    .w_full()
}

fn longest<'a>(lines: impl Iterator<Item = &'a str>) -> Option<usize> {
    let widths = lines.map(|line| line.chars().count()).enumerate();
    widths.max_by_key(|(_, width)| *width).map(|(at, _)| at)
}

#[cfg(test)]
mod tests {
    use super::{CHUNK_LINES, PreparedDiff, longest, merge_highlights, split_path};
    use crate::theme::AppTheme;
    use meh_client::{
        diff::Span,
        syntax::{Token, TokenKind},
        theme::{self, Theme},
    };

    #[test]
    fn code_is_as_wide_as_its_longest_line() {
        let diff = [
            "@@ -1 +1 @@",
            "-let short = 1;",
            "+let much_longer = 1;",
            "",
        ];
        assert_eq!(longest(diff.into_iter()), Some(2));
        assert_eq!(longest([].into_iter()), None);
    }

    #[test]
    fn prepared_diff_build_reply_resolves_selection_and_line_numbers() {
        let raw = "@@ -10,3 +10,4 @@ fn demo()\n context();\n-old_call();\n+new_call();\n+extra_call();\n";
        let prepared = PreparedDiff::new("src/demo.rs", raw);
        let (sel_reply, sel_copy) = prepared
            .build_reply("new_call();\nextra_call();", 0, 2)
            .unwrap();
        assert_eq!(
            sel_reply.part.as_deref(),
            Some(&meh_proto::event::ReplyPart::Selection {
                section: None,
                from: Some(11),
                to: Some(12),
            })
        );
        assert_eq!(sel_reply.excerpt, "new_call();\nextra_call();");
        assert_eq!(
            sel_copy,
            Some(("Copy".into(), "new_call();\nextra_call();".into()))
        );

        let (line_reply, line_copy) = prepared.build_reply("", 0, 3).unwrap();
        assert_eq!(
            line_reply.part.as_deref(),
            Some(&meh_proto::event::ReplyPart::Lines { from: 12, to: 12 })
        );
        assert_eq!(line_reply.excerpt, "extra_call();");
        assert_eq!(
            line_copy,
            Some(("Copy line".into(), "extra_call();".into()))
        );
    }

    #[test]
    fn merged_highlights_stay_ordered_and_non_overlapping() {
        let look = AppTheme::from(theme::ThemePalette::of(Theme::SentryDark, true));
        let tokens = [
            Token {
                start: 0,
                end: 3,
                kind: TokenKind::Keyword,
            },
            Token {
                start: 10,
                end: 20,
                kind: TokenKind::String,
            },
        ];
        let changed = [Span { start: 12, end: 18 }];
        let merged = merge_highlights(24, &tokens, &changed, Some(look.added_word), &look);
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0].0, 0..3);
        assert_eq!(merged[1].0, 10..12);
        assert_eq!(merged[2].0, 12..18);
        assert!(merged[2].1.background_color.is_some());
        assert_eq!(merged[3].0, 18..20);
    }

    #[test]
    fn removed_markdown_fence_does_not_invert_added_fence_state() {
        let look = AppTheme::from(theme::ThemePalette::of(Theme::SentryDark, true));
        let raw = "@@ -1,3 +1,3 @@\n-```js\n+```ts\n const x = 1;\n ```\n";
        let prepared = PreparedDiff::new("notes.md", raw);
        let line = prepared.line(0, 2, &look);
        assert!(
            line.highlights.iter().any(|(range, style)| *range == (0..5)
                && style.color == Some(look.syntax.keyword.into())),
            "code inside fence must stay highlighted as TypeScript"
        );
    }

    #[test]
    fn lazy_chunk_jump_preserves_block_comment_and_theme_switches() {
        let dark = AppTheme::from(theme::ThemePalette::of(Theme::SentryDark, true));
        let light = AppTheme::from(theme::ThemePalette::of(Theme::SentryLight, false));
        let mut raw = String::from("@@ -1,600 +1,600 @@\n");
        raw.push_str(" /* open comment\n");
        for i in 1..CHUNK_LINES * 2 {
            raw.push_str(&format!(" let inside_{i} = {i};\n"));
        }
        raw.push_str(" close comment */\n");
        raw.push_str(" pub fn after() {}\n");

        let prepared = PreparedDiff::new("lib.rs", &raw);
        let in_comment = prepared.line(0, CHUNK_LINES * 2 - 1, &dark);
        assert_eq!(in_comment.highlights.len(), 1);
        assert_eq!(
            in_comment.highlights[0].1.color,
            Some(dark.syntax.comment.into())
        );

        let after_dark = prepared.line(0, CHUNK_LINES * 2 + 1, &dark);
        assert_eq!(
            after_dark.highlights[0].1.color,
            Some(dark.syntax.keyword.into())
        );

        let after_light = prepared.line(0, CHUNK_LINES * 2 + 1, &light);
        assert_eq!(
            after_light.highlights[0].1.color,
            Some(light.syntax.keyword.into())
        );
    }

    #[test]
    fn split_path_keeps_filename_apart_from_directory() {
        assert_eq!(split_path("docs/adapters.md"), ("docs/", "adapters.md"));
        assert_eq!(split_path("calc.py"), ("", "calc.py"));
    }

    #[test]
    fn prepared_diff_matches_eager_parse_and_highlight_on_modified_hunks() {
        let look = AppTheme::from(theme::ThemePalette::of(Theme::SentryDark, true));
        let mut raw = String::from("@@ -1,600 +1,600 @@ fn handle()\n");
        for i in 0..300 {
            raw.push_str(&format!(
                "-    let value_{i} = compute_old({i}, \"alpha_{i}\");\n"
            ));
            raw.push_str(&format!(
                "+    let value_{i} = compute_new({i}, \"beta_{i}\");\n"
            ));
        }

        let eager = meh_client::diff::parse(&raw);
        let prepared = PreparedDiff::new("src/engine.rs", &raw);
        assert_eq!(prepared.total_lines, eager.total_lines());
        assert_eq!(prepared.added, eager.added);
        assert_eq!(prepared.removed, eager.removed);

        let mut old_state = meh_client::syntax::State::default();
        let mut new_state = meh_client::syntax::State::default();
        for (idx, line) in eager.hunks[0].lines.iter().enumerate() {
            let tokens = super::highlight_diff_line(
                meh_client::syntax::Language::Rust,
                line,
                &mut old_state,
                &mut new_state,
            );
            let word_bg = match line.kind {
                meh_client::diff::LineKind::Added => Some(look.added_word),
                meh_client::diff::LineKind::Removed => Some(look.removed_word),
                meh_client::diff::LineKind::Context => None,
            };
            let expected =
                merge_highlights(line.text.len(), &tokens, &line.changed, word_bg, &look);
            let got = prepared.line(0, idx, &look);
            assert_eq!(got.highlights.as_ref(), expected.as_slice(), "line {idx}");
        }
    }
}
