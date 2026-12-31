use super::{PanelView, PanelViewHost};
use crate::{
    cards::{CardEvent, RenderCardCtx},
    panel::{
        AROUND,
        code::{self, PreparedDiff},
        host::Seen,
        layout, reply_menu, view,
    },
    rows::scrolls_by_page,
    theme::{MONO, look},
    ui::{self, Ring as _},
    ui_inspector::{self, Named as _},
};
use gpui_kit::{
    base::{ElementExt as _, TextSelection},
    component::scroll::{ScrollableElement as _, ScrollbarHandle},
    prelude::FluentBuilder as _,
    *,
};
use meh_client::{
    filter_threshold::is_many,
    formatting,
    query::Shows,
    views::{FILE, unfolding_rows, what_opens},
};
use meh_link::{
    api::views::{LookAtPanel, Looked, Saw},
    thread_search,
};
use meh_proto::ui::{Row, View};
use serde_json::Value;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher as _},
    ops::Range,
    rc::Rc,
    sync::{Arc, Weak},
};

const DRAWN_BEYOND_THE_EDGES: Pixels = px(400.);
const MOST_LIVE_QUERIES: usize = 32;
const ESTIMATED_VISIBLE_ROWS: usize = 48;
const FILTER_LABEL: &str = "Filter files";
const SCROLL_WHEEL_LINE_PX: f32 = 24.;

#[derive(Clone, Copy, Default)]
struct HorizontalScrollInner {
    viewport_width: Pixels,
    content_width: Pixels,
    offset_x: Pixels,
}

#[derive(Clone)]
pub(super) struct HorizontalScroll {
    inner: Rc<Cell<HorizontalScrollInner>>,
    list: ListState,
}

impl HorizontalScroll {
    fn new(list: ListState) -> Self {
        Self {
            inner: Rc::new(Cell::new(HorizontalScrollInner::default())),
            list,
        }
    }

    fn sync_viewport_width(&self, width: Pixels) {
        let mut inner = self.inner.get();
        let viewport_width = if width > px(0.) {
            width
        } else {
            self.list.viewport_bounds().size.width
        };
        inner.viewport_width = viewport_width;
        let max_x = Self::max_scroll_x_for(inner.content_width, viewport_width);
        let clamped = inner.offset_x.clamp(-max_x, px(0.));
        let changed = clamped != inner.offset_x;
        inner.offset_x = clamped;
        self.inner.set(inner);
        if changed {
            self.list.splice(0..0, 0);
        }
    }

    fn clamped_offset_x(&self) -> Pixels {
        let mut inner = self.inner.get();
        let max_x = Self::max_scroll_x_for(inner.content_width, inner.viewport_width);
        let clamped = inner.offset_x.clamp(-max_x, px(0.));
        if clamped != inner.offset_x {
            inner.offset_x = clamped;
            self.inner.set(inner);
        }
        clamped
    }

    pub(super) fn scroll_x(&self) -> Pixels {
        (-self.clamped_offset_x()).max(px(0.))
    }

    fn set_content_width(&self, width: Pixels) {
        let mut inner = self.inner.get();
        inner.viewport_width = self.list.viewport_bounds().size.width;
        inner.content_width = width;
        let max_x = Self::max_scroll_x_for(width, inner.viewport_width);
        let clamped = inner.offset_x.clamp(-max_x, px(0.));
        let changed = clamped != inner.offset_x;
        inner.offset_x = clamped;
        self.inner.set(inner);
        if changed {
            self.list.splice(0..0, 0);
        }
    }

    fn reset(&self) {
        let mut inner = self.inner.get();
        if inner.offset_x != px(0.) {
            inner.offset_x = px(0.);
            self.inner.set(inner);
        }
    }

    fn scroll_by(&self, delta_x: Pixels) -> bool {
        let mut inner = self.inner.get();
        inner.viewport_width = self.list.viewport_bounds().size.width;
        let max_x = Self::max_scroll_x_for(inner.content_width, inner.viewport_width);
        let current = inner.offset_x.clamp(-max_x, px(0.));
        let next_x = (current + delta_x).clamp(-max_x, px(0.));
        if next_x == inner.offset_x {
            self.inner.set(inner);
            return false;
        }
        inner.offset_x = next_x;
        self.inner.set(inner);
        self.list.splice(0..0, 0);
        true
    }

    fn max_scroll_x_for(content_width: Pixels, viewport_width: Pixels) -> Pixels {
        if viewport_width <= px(0.) {
            content_width.max(px(0.))
        } else {
            (content_width - viewport_width).max(px(0.))
        }
    }
}

impl ScrollbarHandle for HorizontalScroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.list.viewport_bounds()
    }

    fn offset(&self) -> Point<Pixels> {
        let inner = self.inner.get();
        let viewport_width = self.list.viewport_bounds().size.width;
        let max_x = Self::max_scroll_x_for(inner.content_width, viewport_width);
        point(inner.offset_x.clamp(-max_x, px(0.)), px(0.))
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let mut inner = self.inner.get();
        inner.viewport_width = self.list.viewport_bounds().size.width;
        let max_x = Self::max_scroll_x_for(inner.content_width, inner.viewport_width);
        let next_x = offset.x.clamp(-max_x, px(0.));
        if next_x != inner.offset_x {
            inner.offset_x = next_x;
            self.inner.set(inner);
            self.list.splice(0..0, 0);
        } else {
            self.inner.set(inner);
        }
    }

    fn content_size(&self) -> Size<Pixels> {
        let vp = self.list.viewport_bounds().size;
        let width = self.inner.get().content_width.max(vp.width);
        size(width, vp.height)
    }
}

#[derive(PartialEq, Eq)]
enum UnfoldedKeyState {
    Loaded(usize),
    Error(String),
    Loading(bool),
}

#[derive(PartialEq, Eq)]
struct DiffListKey {
    view_ptr: usize,
    wrap: bool,
    can_open_file: bool,
    top_pad_px: u32,
    files_loaded: usize,
    fields: Vec<(String, String)>,
    unfolded: Vec<Value>,
    unfolded_states: Vec<UnfoldedKeyState>,
}

#[derive(Clone)]
enum DiffListRow {
    TopPad(u32),
    Preamble {
        view: View,
        key: String,
    },
    Filter {
        key: String,
        label: String,
    },
    Summary {
        key: String,
        file_count: usize,
        total_added: u64,
        total_removed: u64,
        all_open: bool,
        all_opens: Rc<Vec<Value>>,
        wrap: bool,
    },
    FileHeader {
        card_key: String,
        path: String,
        counts: Option<(u32, u32)>,
        open: Option<Value>,
        is_open: bool,
        can_open_file: bool,
    },
    StandaloneHeader {
        key: String,
        path: String,
        counts: Option<(u32, u32)>,
        wrap: bool,
        can_open_file: bool,
    },
    DiffEmpty {
        message: &'static str,
        standalone: bool,
    },
    DiffHunkHeader {
        diff_idx: u32,
        diff_ptr: usize,
        file_id: u64,
        hunk_idx: u32,
        is_first_hunk: bool,
    },
    DiffLine {
        diff_idx: u32,
        diff_ptr: usize,
        file_id: u64,
        hunk_idx: u32,
        line_idx: u32,
        doc_order: u64,
        is_first_in_hunk: bool,
        is_last_in_hunk: bool,
    },
    DiffCardFooter {
        standalone: bool,
    },
    UnfoldedLoading {
        is_slow: bool,
    },
    UnfoldedError {
        card_key: String,
        why: String,
    },
    UnfoldedOther {
        card_key: String,
        open: Value,
        looked: Arc<Looked>,
    },
    NoMatches,
    BottomPad,
}

impl PartialEq for DiffListRow {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Preamble { view: a, key: ak }, Self::Preamble { view: b, key: bk }) => {
                ak == bk && a == b
            }
            (Self::Filter { key: ak, label: al }, Self::Filter { key: bk, label: bl }) => {
                ak == bk && al == bl
            }
            (
                Self::Summary {
                    key: ak,
                    file_count: af,
                    total_added: aa,
                    total_removed: ar,
                    all_open: ao,
                    all_opens: aall,
                    wrap: aw,
                },
                Self::Summary {
                    key: bk,
                    file_count: bf,
                    total_added: ba,
                    total_removed: br,
                    all_open: bo,
                    all_opens: ball,
                    wrap: bw,
                },
            ) => {
                ak == bk && af == bf && aa == ba && ar == br && ao == bo && aw == bw && aall == ball
            }
            (
                Self::FileHeader {
                    card_key: ak,
                    path: ap,
                    counts: ac,
                    open: ao,
                    is_open: ai,
                    can_open_file: aof,
                },
                Self::FileHeader {
                    card_key: bk,
                    path: bp,
                    counts: bc,
                    open: bo,
                    is_open: bi,
                    can_open_file: bof,
                },
            ) => ak == bk && ap == bp && ac == bc && ao == bo && ai == bi && aof == bof,
            (
                Self::StandaloneHeader {
                    key: ak,
                    path: ap,
                    counts: ac,
                    wrap: aw,
                    can_open_file: aof,
                },
                Self::StandaloneHeader {
                    key: bk,
                    path: bp,
                    counts: bc,
                    wrap: bw,
                    can_open_file: bof,
                },
            ) => ak == bk && ap == bp && ac == bc && aw == bw && aof == bof,
            (
                Self::DiffEmpty {
                    message: am,
                    standalone: as_,
                },
                Self::DiffEmpty {
                    message: bm,
                    standalone: bs,
                },
            ) => am == bm && as_ == bs,
            (
                Self::DiffHunkHeader {
                    diff_ptr: ap,
                    file_id: af,
                    hunk_idx: ah,
                    is_first_hunk: afh,
                    ..
                },
                Self::DiffHunkHeader {
                    diff_ptr: bp,
                    file_id: bf,
                    hunk_idx: bh,
                    is_first_hunk: bfh,
                    ..
                },
            ) => ap == bp && af == bf && ah == bh && afh == bfh,
            (
                Self::DiffLine {
                    diff_ptr: ap,
                    file_id: af,
                    hunk_idx: ah,
                    line_idx: al,
                    doc_order: ad,
                    is_first_in_hunk: afirst,
                    is_last_in_hunk: alast,
                    ..
                },
                Self::DiffLine {
                    diff_ptr: bp,
                    file_id: bf,
                    hunk_idx: bh,
                    line_idx: bl,
                    doc_order: bd,
                    is_first_in_hunk: bfirst,
                    is_last_in_hunk: blast,
                    ..
                },
            ) => {
                ap == bp
                    && af == bf
                    && ah == bh
                    && al == bl
                    && ad == bd
                    && afirst == bfirst
                    && alast == blast
            }
            (Self::DiffCardFooter { standalone: a }, Self::DiffCardFooter { standalone: b }) => {
                a == b
            }
            (Self::UnfoldedLoading { is_slow: a }, Self::UnfoldedLoading { is_slow: b }) => a == b,
            (
                Self::UnfoldedError {
                    card_key: ak,
                    why: aw,
                },
                Self::UnfoldedError {
                    card_key: bk,
                    why: bw,
                },
            ) => ak == bk && aw == bw,
            (
                Self::UnfoldedOther {
                    card_key: ak,
                    open: ao,
                    looked: al,
                },
                Self::UnfoldedOther {
                    card_key: bk,
                    open: bo,
                    looked: bl,
                },
            ) => ak == bk && ao == bo && Arc::ptr_eq(al, bl),
            (Self::TopPad(a), Self::TopPad(b)) => a == b,
            (Self::NoMatches, Self::NoMatches) | (Self::BottomPad, Self::BottomPad) => true,
            _ => false,
        }
    }
}

pub(super) struct DiffList {
    pub list: ListState,
    pub scroll_x: HorizontalScroll,
    rows: Rc<Vec<DiffListRow>>,
    diffs: Rc<Vec<Rc<PreparedDiff>>>,
    prepared_by_looked: HashMap<usize, (Weak<Looked>, Rc<PreparedDiff>)>,
    file_row_spans: Vec<(Value, Range<usize>)>,
    visible_range: Rc<Cell<(usize, usize)>>,
    scroll_handler_wired: bool,
    last_follow_queries: Vec<Value>,
    last_follow_active: bool,
    last_key: Option<DiffListKey>,
    last_files_loaded: usize,
    pending_scroll: Rc<Cell<Option<Point<Pixels>>>>,
    last_pending_y: Cell<Option<Pixels>>,
}

impl Default for DiffList {
    fn default() -> Self {
        let list = ListState::new(0, ListAlignment::Top, DRAWN_BEYOND_THE_EDGES)
            .with_uniform_item_height(px(code::DIFF_LINE_HEIGHT));
        let scroll_x = HorizontalScroll::new(list.clone());
        Self {
            list,
            scroll_x,
            rows: Rc::new(Vec::new()),
            diffs: Rc::new(Vec::new()),
            prepared_by_looked: HashMap::new(),
            file_row_spans: Vec::new(),
            visible_range: Rc::new(Cell::new((0, 0))),
            scroll_handler_wired: false,
            last_follow_queries: Vec::new(),
            last_follow_active: false,
            last_key: None,
            last_files_loaded: 0,
            pending_scroll: Rc::new(Cell::new(None)),
            last_pending_y: Cell::new(None),
        }
    }
}

impl DiffList {
    pub(super) fn scroll_offset(&self) -> Point<Pixels> {
        point(
            self.scroll_x.offset().x,
            self.list.scroll_px_offset_for_scrollbar().y,
        )
    }

    pub(super) fn set_pending_scroll(&self, offset: Point<Pixels>) {
        self.pending_scroll.set(Some(offset));
        self.last_pending_y.set(None);
    }

    pub(super) fn clear_pending_scroll(&self) {
        self.pending_scroll.set(None);
        self.last_pending_y.set(None);
    }

    pub(super) fn on_wrap_toggled(&mut self) {
        self.clear_pending_scroll();
        self.scroll_x.reset();
        self.list.remeasure();
    }

    pub(super) fn clear_follow(&mut self) {
        self.last_follow_queries.clear();
        self.last_follow_active = false;
    }

    pub(super) fn reset_for_navigation(&mut self) {
        self.list
            .reset_with_uniform_height(0, px(code::DIFF_LINE_HEIGHT));
        self.scroll_x.reset();
        self.rows = Rc::new(Vec::new());
        self.diffs = Rc::new(Vec::new());
        self.file_row_spans.clear();
        self.visible_range.set((0, 0));
        self.last_follow_queries.clear();
        self.last_follow_active = false;
        self.last_key = None;
        self.last_files_loaded = 0;
        self.clear_pending_scroll();
    }

    fn sync_visible_from_list(&self) {
        let count = self.rows.len();
        if count == 0 {
            self.visible_range.set((0, 0));
            return;
        }
        let top = self.list.logical_scroll_top().item_ix.min(count - 1);
        let (prev_start, prev_end) = self.visible_range.get();
        if top != prev_start || prev_end <= prev_start {
            let end = top.saturating_add(ESTIMATED_VISIBLE_ROWS).min(count);
            self.visible_range.set((top, end));
        }
    }

    fn prepare_for_looked(
        &mut self,
        looked: &Arc<Looked>,
        path: &str,
        text: &str,
    ) -> Rc<PreparedDiff> {
        let ptr = Arc::as_ptr(looked) as usize;
        if let Some((weak, prepared)) = self.prepared_by_looked.get(&ptr)
            && weak.ptr_eq(&Arc::downgrade(looked))
        {
            return prepared.clone();
        }
        if self.prepared_by_looked.len() > 256 {
            self.prepared_by_looked
                .retain(|_, (weak, _)| weak.strong_count() > 0);
        }
        let prepared = code::prepared_diff(path, text);
        self.prepared_by_looked
            .insert(ptr, (Arc::downgrade(looked), prepared.clone()));
        prepared
    }

    fn sync_rows(
        &mut self,
        new_rows: Vec<DiffListRow>,
        new_diffs: Vec<Rc<PreparedDiff>>,
        filter_handles: &HashMap<String, FocusHandle>,
        files_loaded: usize,
    ) {
        let max_width = new_diffs
            .iter()
            .map(|diff| {
                diff.gutter_width()
                    + px(diff.max_line_chars as f32 * code::DIFF_MONO_CHAR_WIDTH + 24.)
                    + px(AROUND * 2.)
            })
            .fold(px(0.), Pixels::max);
        self.scroll_x.set_content_width(max_width);

        let files_changed = files_loaded != self.last_files_loaded;
        self.last_files_loaded = files_loaded;

        let old_rows = &self.rows;
        let (old_range, new_range) = diff_row_slice(old_rows, &new_rows);
        if old_range.is_empty() && new_range.is_empty() {
            self.diffs = Rc::new(new_diffs);
            if files_changed {
                self.remeasure_embedded_views();
            }
            return;
        }

        let new_slice = &new_rows[new_range];
        let has_filter = new_slice
            .iter()
            .any(|row| matches!(row, DiffListRow::Filter { .. }));
        if has_filter {
            let handles: Vec<Option<FocusHandle>> = new_slice
                .iter()
                .map(|row| match row {
                    DiffListRow::Filter { key, .. } => filter_handles.get(key).cloned(),
                    _ => None,
                })
                .collect();
            self.list.splice_focusable(old_range, handles);
        } else {
            self.list.splice(old_range, new_slice.len());
        }

        self.rows = Rc::new(new_rows);
        self.diffs = Rc::new(new_diffs);
        if files_changed {
            self.remeasure_embedded_views();
        }
    }

    fn remeasure_embedded_views(&self) {
        for (ix, row) in self.rows.iter().enumerate() {
            if matches!(
                row,
                DiffListRow::Preamble { .. } | DiffListRow::UnfoldedOther { .. }
            ) {
                self.list.remeasure_items(ix..ix + 1);
            }
        }
    }

    fn apply_pending_scroll(
        &self,
        wrap: bool,
        has_active_loading: bool,
        entity: WeakEntity<PanelView>,
        window: &mut Window,
    ) {
        if self.list.is_scrollbar_dragging() {
            self.clear_pending_scroll();
            return;
        }
        let Some(offset) = self.pending_scroll.get() else {
            return;
        };
        if self.rows.is_empty() {
            return;
        }
        if self.list.viewport_bounds().size.height <= px(0.) {
            window.on_next_frame(move |_, cx| {
                let _ = entity.update(cx, |_, cx| cx.notify());
            });
            return;
        }
        if let Some(prev_y) = self.last_pending_y.get() {
            let now_y = self.list.scroll_px_offset_for_scrollbar().y;
            if (now_y - prev_y).abs() > px(1.) {
                self.clear_pending_scroll();
                return;
            }
        }
        if offset.y < px(0.) {
            self.list.set_offset_from_scrollbar(point(px(0.), offset.y));
        }
        if !wrap && offset.x < px(0.) {
            self.scroll_x.set_offset(point(offset.x, px(0.)));
        }
        let target_y = (-offset.y).max(px(0.));
        let reached = self.list.max_offset_for_scrollbar().y >= target_y;
        if !has_active_loading || reached {
            self.clear_pending_scroll();
        } else {
            self.last_pending_y
                .set(Some(self.list.scroll_px_offset_for_scrollbar().y));
        }
    }
}

fn diff_row_slice<T: PartialEq>(old: &[T], new: &[T]) -> (Range<usize>, Range<usize>) {
    let min_len = old.len().min(new.len());
    let mut prefix = 0;
    while prefix < min_len && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < min_len - prefix && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix] {
        suffix += 1;
    }
    (prefix..old.len() - suffix, prefix..new.len() - suffix)
}

fn span_distance(span: &Range<usize>, center: usize) -> usize {
    if center < span.start {
        span.start - center
    } else {
        center.saturating_sub(span.end)
    }
}

fn select_active_unfolded(
    unfolded: &[Value],
    file_row_spans: &[(Value, Range<usize>)],
    visible_range: Range<usize>,
    limit: usize,
) -> Vec<Value> {
    if unfolded.len() <= limit {
        return unfolded.to_vec();
    }
    if file_row_spans.is_empty() {
        return unfolded.iter().take(limit).cloned().collect();
    }
    let center = (visible_range.start + visible_range.end) / 2;
    let span_map: HashMap<&Value, &Range<usize>> = file_row_spans
        .iter()
        .map(|(open, span)| (open, span))
        .collect();
    let mut ranked: Vec<(usize, usize, &Value)> = unfolded
        .iter()
        .enumerate()
        .map(|(order, open)| {
            let dist = span_map
                .get(open)
                .map(|span| span_distance(span, center))
                .unwrap_or(usize::MAX);
            (dist, order, open)
        })
        .collect();
    ranked.sort_unstable_by_key(|(dist, order, _)| (*dist, *order));
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, _, open)| open.clone())
        .collect()
}

fn hash_u64(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn line_element_id(file_id: u64, hunk_idx: u32, line_idx: u32) -> ElementId {
    let mut x = file_id ^ ((u64::from(hunk_idx) << 32) | u64::from(line_idx));
    x = x.wrapping_mul(0x9e37_79b9_7f4a_7c15);
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    ElementId::NamedInteger(SharedString::new_static("dl"), x)
}

fn hunk_ctx_element_id(file_id: u64, hunk_idx: u32) -> ElementId {
    let x = file_id.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ u64::from(hunk_idx);
    ElementId::NamedInteger(SharedString::new_static("hc"), x)
}

pub(super) fn has_unfolding(view: &View) -> bool {
    match view {
        View::Column { children } => children.iter().any(has_unfolding),
        other => unfolding_rows(other).is_some(),
    }
}

pub(super) fn standalone_diff_in(view: &View) -> Option<(&str, &str)> {
    match view {
        View::Diff { path, text } => Some((path.as_str(), text.as_str())),
        View::Column { children } => match children.as_slice() {
            [View::Diff { path, text }] => Some((path.as_str(), text.as_str())),
            _ => None,
        },
        _ => None,
    }
}

fn collect_unfolding<'a>(view: &'a View, out: &mut Vec<&'a Row>) {
    match view {
        View::Column { children } => {
            for child in children {
                collect_unfolding(child, out);
            }
        }
        other => {
            if let Some(rows) = unfolding_rows(other) {
                out.extend(rows);
            }
        }
    }
}

fn looked_in(now: &Shows<Looked>) -> Option<&Arc<Looked>> {
    match now {
        Shows::Here { answer, .. } | Shows::Before { answer, .. } => Some(answer),
        Shows::NotYet { .. } | Shows::Not { .. } => None,
    }
}

fn flush_preamble(pending: &mut Vec<(String, View)>, rows: &mut Vec<DiffListRow>) {
    if pending.is_empty() {
        return;
    }
    if pending.len() == 1 {
        let (key, view) = pending.remove(0);
        rows.push(DiffListRow::Preamble { view, key });
        return;
    }
    let key = pending[0].0.clone();
    let children = pending.drain(..).map(|(_, view)| view).collect();
    rows.push(DiffListRow::Preamble {
        view: View::Column { children },
        key,
    });
}

fn push_diff_rows(
    rows: &mut Vec<DiffListRow>,
    diffs: &mut Vec<Rc<PreparedDiff>>,
    prepared: Rc<PreparedDiff>,
    file_id: u64,
    file_ordinal: usize,
    standalone: bool,
) {
    if prepared.is_empty {
        rows.push(DiffListRow::DiffEmpty {
            message: prepared.empty_message(),
            standalone,
        });
        return;
    }

    let diff_idx = diffs.len() as u32;
    let diff_ptr = Rc::as_ptr(&prepared) as usize;
    let mut line_ordinal = 0_u64;
    for (hunk_idx, hunk) in prepared.hunks.iter().enumerate() {
        rows.push(DiffListRow::DiffHunkHeader {
            diff_idx,
            diff_ptr,
            file_id,
            hunk_idx: hunk_idx as u32,
            is_first_hunk: hunk_idx == 0,
        });
        let last = hunk.line_count.saturating_sub(1);
        for line_idx in 0..hunk.line_count {
            line_ordinal += 1;
            let doc_order = ((file_ordinal as u64) << 32) | line_ordinal;
            rows.push(DiffListRow::DiffLine {
                diff_idx,
                diff_ptr,
                file_id,
                hunk_idx: hunk_idx as u32,
                line_idx: line_idx as u32,
                doc_order,
                is_first_in_hunk: line_idx == 0,
                is_last_in_hunk: line_idx == last,
            });
        }
    }
    diffs.push(prepared);
    rows.push(DiffListRow::DiffCardFooter { standalone });
}

impl PanelView {
    pub(super) fn uses_diff_list(&self) -> bool {
        let Some(view) = self.view() else {
            return false;
        };
        if standalone_diff_in(view).is_some() {
            return true;
        }
        self.shown_at.is_null()
            && self.around.search.is_none()
            && self.unfolded_seen.is_none()
            && has_unfolding(view)
    }

    pub(super) fn toggle_unfolded(&mut self, open: Value) {
        if let Some(at) = self.unfolded.iter().position(|it| it == &open) {
            self.unfolded.remove(at);
        } else {
            self.unfolded.push(open);
        }
    }

    pub(super) fn diff_limit_for(&self, key: &str) -> usize {
        self.diff_limit
            .get(key)
            .copied()
            .unwrap_or(code::INITIAL_LINES)
    }

    pub(super) fn show_more_diff_lines(&mut self, key: String) {
        let next = self.diff_limit_for(&key).saturating_add(code::LINE_CHUNK);
        self.diff_limit.insert(key, next);
    }

    pub(super) fn follow_unfolded(&mut self, cx: &App) {
        if !self.is_shown || !self.looking.is_null() || self.around.search.is_some() {
            if self.diff_list.last_follow_active {
                self.unfolded_views
                    .are(&self.hub.read(cx).board, None::<LookAtPanel>);
                self.diff_list.last_follow_queries.clear();
                self.diff_list.last_follow_active = false;
            }
            return;
        }

        let opens: Vec<Value> = match self.view() {
            Some(view) => {
                let mut rows = Vec::new();
                collect_unfolding(view, &mut rows);
                rows.into_iter()
                    .filter_map(|row| row.open.clone())
                    .collect()
            }
            None => Vec::new(),
        };
        if opens.is_empty() {
            if self.diff_list.last_follow_active {
                self.unfolded_views
                    .are(&self.hub.read(cx).board, None::<LookAtPanel>);
                self.diff_list.last_follow_queries.clear();
                self.diff_list.last_follow_active = false;
            }
            return;
        }

        let open_set: HashSet<&Value> = opens.iter().collect();
        self.unfolded.retain(|it| open_set.contains(it));
        if !self.unfolded_initialized {
            if let Some(first) = opens.first() {
                self.unfolded.push(first.clone());
            }
            self.unfolded_initialized = true;
        }

        let (vis_start, vis_end) = self.diff_list.visible_range.get();
        let active = select_active_unfolded(
            &self.unfolded,
            &self.diff_list.file_row_spans,
            vis_start..vis_end,
            MOST_LIVE_QUERIES,
        );

        if self.diff_list.last_follow_active && self.diff_list.last_follow_queries == active {
            return;
        }

        let thread = self.thread;
        let panel = self.panel.clone();
        let queries = active.iter().map(|open| LookAtPanel {
            thread,
            panel: panel.clone(),
            at: Some(open.clone()),
            page_hash: None,
            supports_prompt: false,
            supports_copy: false,
        });
        self.unfolded_views.are(&self.hub.read(cx).board, queries);
        self.diff_list.last_follow_queries = active;
        self.diff_list.last_follow_active = true;
    }

    fn wire_diff_scroll_handler(&mut self, cx: &mut Context<Self>) {
        if self.diff_list.scroll_handler_wired {
            return;
        }
        self.diff_list.scroll_handler_wired = true;
        let visible_range = self.diff_list.visible_range.clone();
        let pending_scroll = self.diff_list.pending_scroll.clone();
        let entity = cx.entity().downgrade();
        self.diff_list.list.set_scroll_handler(move |event, _, cx| {
            pending_scroll.set(None);
            let next = (event.visible_range.start, event.visible_range.end);
            let prev = visible_range.replace(next);
            if prev != next {
                let entity = entity.clone();
                cx.defer(move |cx| {
                    let _ = entity.update(cx, |this, cx| {
                        if this.unfolded.len() > MOST_LIVE_QUERIES {
                            this.follow_unfolded(cx);
                        }
                    });
                });
            }
        });
    }

    fn unfolded_looked_for(&self, open: &Value, cx: &App) -> (Shows<Looked>, Option<Arc<Looked>>) {
        let query = LookAtPanel {
            thread: self.thread,
            panel: self.panel.clone(),
            at: Some(open.clone()),
            page_hash: None,
            supports_prompt: false,
            supports_copy: false,
        };
        let now = self.unfolded_views.now(&query);
        let looked = looked_in(&now)
            .cloned()
            .or_else(|| self.hub.read(cx).board.cached(&query));
        (now, looked)
    }

    #[expect(clippy::too_many_arguments, reason = "internal render helper")]
    pub(super) fn render_diff_list_view(
        &mut self,
        looked: &Arc<Looked>,
        view: &View,
        key: &str,
        top_pad: Pixels,
        ctx: &RenderCardCtx<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let holes = ctx.holes.clone();
        let spots = ctx.spots.clone();
        self.wire_diff_scroll_handler(cx);

        self.diff_list.sync_visible_from_list();
        if self.unfolded.len() > MOST_LIVE_QUERIES {
            self.follow_unfolded(cx);
        }

        let wrap = !self.diff_nowrap;
        let can_open_file = what_opens(&self.hub.read(cx).index, FILE).is_some();
        let top_pad_px = f32::from(top_pad).max(0.).round() as u32;

        let next_key = self.compute_diff_list_key(
            looked,
            view,
            key,
            wrap,
            can_open_file,
            top_pad_px,
            &holes,
            &spots,
            window,
            cx,
        );

        if self.diff_list.last_key.as_ref() != Some(&next_key) {
            if self
                .diff_list
                .last_key
                .as_ref()
                .is_some_and(|prev| prev.fields != next_key.fields)
            {
                self.diff_list.clear_pending_scroll();
            }
            let mut rows = Vec::new();
            let mut diffs = Vec::new();
            let mut filter_handles = HashMap::new();
            let mut file_row_spans = Vec::new();

            if top_pad_px > 0 {
                rows.push(DiffListRow::TopPad(top_pad_px));
            }

            if let Some((path, text)) = standalone_diff_in(view) {
                let prepared = self.diff_list.prepare_for_looked(looked, path, text);
                let counts = (!prepared.is_empty).then_some((prepared.added, prepared.removed));
                rows.push(DiffListRow::StandaloneHeader {
                    key: key.to_owned(),
                    path: path.to_owned(),
                    counts,
                    wrap,
                    can_open_file,
                });
                let file_id = hash_u64(&(key, path));
                push_diff_rows(&mut rows, &mut diffs, prepared, file_id, 1, true);
                rows.push(DiffListRow::BottomPad);
            } else {
                let mut file_ordinal = 1_usize;
                let mut pending_preamble = Vec::new();
                self.build_unfolding_rows(
                    view,
                    key,
                    wrap,
                    can_open_file,
                    &holes,
                    &spots,
                    &mut file_ordinal,
                    &mut pending_preamble,
                    &mut rows,
                    &mut diffs,
                    &mut filter_handles,
                    &mut file_row_spans,
                    window,
                    cx,
                );
                flush_preamble(&mut pending_preamble, &mut rows);
                rows.push(DiffListRow::BottomPad);
            }

            self.diff_list.file_row_spans = file_row_spans;
            self.diff_list
                .sync_rows(rows, diffs, &filter_handles, self.files.len());
            self.diff_list.last_key = Some(next_key);

            self.diff_list.sync_visible_from_list();
            if self.unfolded.len() > MOST_LIVE_QUERIES {
                self.follow_unfolded(cx);
            }
        }

        let has_active_loading = self.diff_list.last_follow_queries.iter().any(|open| {
            let (now, looked) = self.unfolded_looked_for(open, cx);
            looked.is_none() && matches!(now, Shows::NotYet { .. })
        });
        self.diff_list.apply_pending_scroll(
            wrap,
            has_active_loading,
            cx.entity().downgrade(),
            window,
        );
        self.diff_list.sync_visible_from_list();
        self.diff_list.scroll_x.sync_viewport_width(px(ctx.width));
        if self.unfolded.len() > MOST_LIVE_QUERIES {
            self.follow_unfolded(cx);
        }

        let scroll_x = self.diff_list.scroll_x.clone();
        let current_scroll_x = scroll_x.scroll_x();
        let list_state = self.diff_list.list.clone();
        let rows_rc = self.diff_list.rows.clone();
        let diffs_rc = self.diff_list.diffs.clone();

        let rendered_list = list(
            list_state.clone(),
            cx.processor(move |this: &mut Self, row_ix, window, cx| {
                let Some(row) = rows_rc.get(row_ix) else {
                    return div().into_any_element();
                };
                this.render_diff_list_row(
                    row,
                    &diffs_rc,
                    !this.diff_nowrap,
                    current_scroll_x,
                    &holes,
                    &spots,
                    window,
                    cx,
                )
            }),
        );

        let capture_scroll_x = scroll_x.clone();
        let capture_pending = self.diff_list.pending_scroll.clone();
        let is_nowrap = self.diff_nowrap;
        let wheel_capture = canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |_, hitbox, window, _| {
                let capture_scroll_x = capture_scroll_x.clone();
                let capture_pending = capture_pending.clone();
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) {
                        return;
                    }
                    capture_pending.set(None);
                    if !is_nowrap {
                        return;
                    }
                    let delta = event.delta.pixel_delta(px(SCROLL_WHEEL_LINE_PX));
                    if event.modifiers.shift && delta.y != px(0.) {
                        if capture_scroll_x.scroll_by(delta.y) {
                            window.refresh();
                        }
                        cx.stop_propagation();
                    } else if delta.x != px(0.) && capture_scroll_x.scroll_by(delta.x) {
                        window.refresh();
                    }
                });
            },
        )
        .absolute()
        .inset_0();

        let key_list = list_state.clone();
        let key_pending = self.diff_list.pending_scroll.clone();
        let sel_id = SharedString::from(format!("diff-list-sel-{}", self.panel));

        div()
            .id("tool")
            .relative()
            .size_full()
            .capture_key_down(cx.listener(move |this, event, _, cx| {
                if scrolls_by_page(&key_list, event) {
                    key_pending.set(None);
                    this.diff_list.sync_visible_from_list();
                    if this.unfolded.len() > MOST_LIVE_QUERIES {
                        this.follow_unfolded(cx);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .child(rendered_list.size_full())
            .child(wheel_capture)
            .vertical_scrollbar(&list_state)
            .when(!wrap, |el| el.horizontal_scrollbar(&scroll_x))
            .contain_text_selection(sel_id)
            .into_any_element()
    }

    #[expect(clippy::too_many_arguments, reason = "internal key builder")]
    fn compute_diff_list_key(
        &mut self,
        looked: &Arc<Looked>,
        view: &View,
        key: &str,
        wrap: bool,
        can_open_file: bool,
        top_pad_px: u32,
        holes: &ui::Holes,
        spots: &ui::Spots,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DiffListKey {
        if standalone_diff_in(view).is_none() {
            self.ensure_filter_fields(view, key, holes, spots, window, cx);
        }
        let fields = self
            .fields
            .iter()
            .map(|(k, field)| (k.clone(), field.read(cx).value().to_string()))
            .collect();
        let unfolded_states = self
            .unfolded
            .iter()
            .map(|open| {
                let (now, cached) = self.unfolded_looked_for(open, cx);
                if let Some(ans) = cached {
                    UnfoldedKeyState::Loaded(Arc::as_ptr(&ans) as usize)
                } else {
                    match now {
                        Shows::Not { why } => UnfoldedKeyState::Error(why),
                        Shows::NotYet { is_slow } => UnfoldedKeyState::Loading(is_slow),
                        _ => UnfoldedKeyState::Loading(false),
                    }
                }
            })
            .collect();
        DiffListKey {
            view_ptr: Arc::as_ptr(looked) as usize,
            wrap,
            can_open_file,
            top_pad_px,
            files_loaded: self.files.len(),
            fields,
            unfolded: self.unfolded.clone(),
            unfolded_states,
        }
    }

    fn ensure_filter_fields(
        &mut self,
        view: &View,
        key: &str,
        holes: &ui::Holes,
        spots: &ui::Spots,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let View::Column { children } = view {
            for (at, child) in children.iter().enumerate() {
                let child_key = format!("{key}.{at}");
                self.ensure_filter_fields(child, &child_key, holes, spots, window, cx);
            }
            return;
        }
        let Some(file_rows) = unfolding_rows(view) else {
            return;
        };
        let find = match view {
            View::Rows { find, .. } => find.as_deref(),
            _ => None,
        };
        let filter_label = find
            .map(str::to_owned)
            .or_else(|| is_many(file_rows.len()).then(|| FILTER_LABEL.to_owned()));
        if let Some(label) = filter_label {
            let entity = cx.entity();
            let mut host = PanelViewHost::new(self, entity, holes.clone(), spots.clone());
            let _ = view::find_field(&mut host, key, &label, window, cx);
        }
    }

    #[expect(clippy::too_many_arguments, reason = "internal list builder")]
    fn build_unfolding_rows(
        &mut self,
        view: &View,
        key: &str,
        wrap: bool,
        can_open_file: bool,
        holes: &ui::Holes,
        spots: &ui::Spots,
        file_ordinal: &mut usize,
        pending_preamble: &mut Vec<(String, View)>,
        rows: &mut Vec<DiffListRow>,
        diffs: &mut Vec<Rc<PreparedDiff>>,
        filter_handles: &mut HashMap<String, FocusHandle>,
        file_row_spans: &mut Vec<(Value, Range<usize>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let View::Column { children } = view {
            for (at, child) in children.iter().enumerate() {
                let child_key = format!("{key}.{at}");
                self.build_unfolding_rows(
                    child,
                    &child_key,
                    wrap,
                    can_open_file,
                    holes,
                    spots,
                    file_ordinal,
                    pending_preamble,
                    rows,
                    diffs,
                    filter_handles,
                    file_row_spans,
                    window,
                    cx,
                );
            }
            return;
        }

        let Some(file_rows) = unfolding_rows(view) else {
            pending_preamble.push((key.to_owned(), view.clone()));
            return;
        };

        flush_preamble(pending_preamble, rows);

        let find = match view {
            View::Rows { find, .. } => find.as_deref(),
            _ => None,
        };
        let filter_label = find
            .map(str::to_owned)
            .or_else(|| is_many(file_rows.len()).then(|| FILTER_LABEL.to_owned()));
        let field = filter_label.as_deref().map(|label| {
            let entity = cx.entity();
            let mut host = PanelViewHost::new(self, entity, holes.clone(), spots.clone());
            view::find_field(&mut host, key, label, window, cx)
        });
        let words = field
            .as_ref()
            .map(|field| field.read(cx).value())
            .unwrap_or_default();

        if let (Some(field), Some(label)) = (field, filter_label) {
            filter_handles.insert(key.to_owned(), field.focus_handle(cx));
            rows.push(DiffListRow::Filter {
                key: key.to_owned(),
                label,
            });
        }

        let (total_added, total_removed) = file_rows.iter().fold((0_u64, 0_u64), |sum, row| {
            let (added, removed) = row.counts.unwrap_or_default();
            (sum.0 + u64::from(added), sum.1 + u64::from(removed))
        });

        let unfolded_set: HashSet<&Value> = self.unfolded.iter().collect();
        let all_opens: Vec<Value> = file_rows
            .iter()
            .filter_map(|row| row.open.clone())
            .collect();
        let all_open =
            !all_opens.is_empty() && all_opens.iter().all(|open| unfolded_set.contains(open));

        rows.push(DiffListRow::Summary {
            key: key.to_owned(),
            file_count: file_rows.len(),
            total_added,
            total_removed,
            all_open,
            all_opens: Rc::new(all_opens),
            wrap,
        });

        let mut matched_any = false;
        for (at, row) in file_rows.iter().enumerate() {
            let this_file_ordinal = *file_ordinal;
            *file_ordinal += 1;
            if !words.is_empty() && thread_search::score(&words, &row.title, "").is_none() {
                continue;
            }
            matched_any = true;
            let card_key = format!("{key}.{at}");
            let is_open = row
                .open
                .as_ref()
                .is_some_and(|open| unfolded_set.contains(open));
            let span_start = rows.len();

            rows.push(DiffListRow::FileHeader {
                card_key: card_key.clone(),
                path: row.title.clone(),
                counts: row.counts,
                open: row.open.clone(),
                is_open,
                can_open_file,
            });

            if is_open && let Some(open) = &row.open {
                let (now, looked) = self.unfolded_looked_for(open, cx);
                if let Some(looked) = looked {
                    match &looked.is {
                        Saw::View(inner_view) => match inner_view.as_ref() {
                            View::Diff { path, text } => {
                                let effective_path = if path.is_empty() {
                                    row.title.as_str()
                                } else {
                                    path.as_str()
                                };
                                let prepared = self.diff_list.prepare_for_looked(
                                    &looked,
                                    effective_path,
                                    text,
                                );
                                let file_id = hash_u64(&card_key);
                                push_diff_rows(
                                    rows,
                                    diffs,
                                    prepared,
                                    file_id,
                                    this_file_ordinal,
                                    false,
                                );
                            }
                            _ => {
                                rows.push(DiffListRow::UnfoldedOther {
                                    card_key,
                                    open: open.clone(),
                                    looked,
                                });
                            }
                        },
                        Saw::Failed(why) => {
                            rows.push(DiffListRow::UnfoldedError {
                                card_key,
                                why: why.clone(),
                            });
                        }
                    }
                } else {
                    match now {
                        Shows::Not { why } => {
                            rows.push(DiffListRow::UnfoldedError { card_key, why });
                        }
                        Shows::NotYet { is_slow } => {
                            rows.push(DiffListRow::UnfoldedLoading { is_slow });
                        }
                        _ => {
                            rows.push(DiffListRow::UnfoldedLoading { is_slow: false });
                        }
                    }
                }
            }

            if let Some(open) = &row.open {
                file_row_spans.push((open.clone(), span_start..rows.len()));
            }
        }

        if !matched_any && !words.is_empty() {
            rows.push(DiffListRow::NoMatches);
        }
    }

    #[expect(clippy::too_many_arguments, reason = "internal row renderer")]
    fn render_diff_list_row(
        &mut self,
        row: &DiffListRow,
        diffs: &[Rc<PreparedDiff>],
        wrap: bool,
        scroll_x: Pixels,
        holes: &ui::Holes,
        spots: &ui::Spots,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = self.surface_look(cx);
        let entity = cx.entity();
        match row {
            DiffListRow::TopPad(height) => div().w_full().h(px(*height as f32)).into_any_element(),
            DiffListRow::Preamble { view, key } => {
                let mut host = PanelViewHost::new(self, entity, holes.clone(), spots.clone());
                let rendered = view::render_view(&mut host, view, key.clone(), window, cx);
                div()
                    .w_full()
                    .px(px(AROUND))
                    .pb(px(layout::ITEM_GAP))
                    .child(rendered)
                    .into_any_element()
            }
            DiffListRow::Filter { key, label } => {
                let mut host = PanelViewHost::new(self, entity, holes.clone(), spots.clone());
                let field = view::find_field(&mut host, key, label, window, cx);
                let input = ui::input(&field).cleanable().aria_label(label.clone());
                div()
                    .w_full()
                    .px(px(AROUND))
                    .pb(px(8.))
                    .child(ui_inspector::field(label.clone(), input))
                    .into_any_element()
            }
            DiffListRow::Summary {
                key,
                file_count,
                total_added,
                total_removed,
                all_open,
                all_opens,
                wrap: is_wrapped,
            } => {
                let wrap_entity = entity.clone();
                let all_open = *all_open;
                let summary = div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(ui::text::NOTE)
                    .child(
                        div()
                            .text_color(look.quiet)
                            .child(formatting::count(*file_count as u64, "file")),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .font_family(MONO)
                            .font_features(ui::even_digits())
                            .child(
                                div()
                                    .text_color(look.added)
                                    .child(format!("+{total_added}")),
                            )
                            .child(
                                div()
                                    .text_color(look.removed)
                                    .child(format!("−{total_removed}")),
                            ),
                    )
                    .child(div().flex_1())
                    .child(code::tool_pill(
                        SharedString::from(format!("wrap-{key}")),
                        "Wrap",
                        "Wrap",
                        *is_wrapped,
                        &look,
                        move |_, _, cx| {
                            wrap_entity.update(cx, |this, cx| {
                                this.diff_nowrap = !this.diff_nowrap;
                                this.diff_list.on_wrap_toggled();
                                cx.notify();
                            });
                        },
                    ))
                    .when(all_opens.len() > 1, |bar| {
                        let label = if all_open {
                            "Collapse all"
                        } else {
                            "Expand all"
                        };
                        let targets = all_opens.clone();
                        let toggle_entity = entity.clone();
                        bar.child(code::tool_pill(
                            SharedString::from(format!("toggle-all-{key}")),
                            label,
                            label,
                            false,
                            &look,
                            move |_, _, cx| {
                                toggle_entity.update(cx, |this, cx| {
                                    this.diff_list.clear_pending_scroll();
                                    if all_open {
                                        let drop_set: HashSet<&Value> = targets.iter().collect();
                                        this.unfolded.retain(|it| !drop_set.contains(it));
                                    } else {
                                        let existing: HashSet<Value> =
                                            this.unfolded.iter().cloned().collect();
                                        for target in targets.iter() {
                                            if !existing.contains(target) {
                                                this.unfolded.push(target.clone());
                                            }
                                        }
                                    }
                                    this.follow_unfolded(cx);
                                    cx.notify();
                                });
                            },
                        ))
                    });
                div()
                    .w_full()
                    .px(px(AROUND))
                    .pb(px(8.))
                    .child(summary)
                    .into_any_element()
            }
            DiffListRow::FileHeader {
                card_key,
                path,
                counts,
                open,
                is_open,
                can_open_file,
            } => {
                let open_for_toggle = open.clone();
                let toggle_entity = entity.clone();
                let on_toggle: code::ClickHandler = Box::new(move |_, _, cx| {
                    if let Some(open) = open_for_toggle.clone() {
                        toggle_entity.update(cx, |this, cx| {
                            this.diff_list.clear_pending_scroll();
                            this.toggle_unfolded(open);
                            this.diff_list.sync_visible_from_list();
                            this.follow_unfolded(cx);
                            cx.notify();
                        });
                    }
                });
                let open_file_path = path.clone();
                let open_file_entity = entity.clone();
                let on_open_file = (*is_open && *can_open_file).then(|| -> code::ClickHandler {
                    Box::new(move |_, _, cx| {
                        cx.stop_propagation();
                        open_file_entity.update(cx, |_, cx| {
                            cx.emit(CardEvent::OpenFile(open_file_path.clone()));
                        });
                    })
                });
                let head = code::file_card_header(
                    code::FileHeader {
                        id: SharedString::from(format!("file-head-{card_key}")),
                        path,
                        counts: *counts,
                        unfolded: Some(*is_open),
                        wrap: None,
                        on_open_file,
                        on_toggle: Some(on_toggle),
                        in_list: true,
                        holes,
                    },
                    &look,
                )
                .map(|el| {
                    if *is_open {
                        el.rounded_t(ui::corner::CARD)
                    } else {
                        el.rounded(ui::corner::CARD)
                    }
                });
                div()
                    .w_full()
                    .px(px(AROUND))
                    .when(!*is_open, |el| el.pb(px(8.)))
                    .child(head)
                    .into_any_element()
            }
            DiffListRow::StandaloneHeader {
                key,
                path,
                counts,
                wrap: is_wrapped,
                can_open_file,
            } => {
                let wrap_entity = entity.clone();
                let on_toggle_wrap: code::ClickHandler = Box::new(move |_, _, cx| {
                    wrap_entity.update(cx, |this, cx| {
                        this.diff_nowrap = !this.diff_nowrap;
                        this.diff_list.on_wrap_toggled();
                        cx.notify();
                    });
                });
                let open_path = path.clone();
                let open_entity = entity.clone();
                let on_open_file = (*can_open_file).then(|| -> code::ClickHandler {
                    Box::new(move |_, _, cx| {
                        open_entity.update(cx, |_, cx| {
                            cx.emit(CardEvent::OpenFile(open_path.clone()));
                        });
                    })
                });
                let head = code::file_card_header(
                    code::FileHeader {
                        id: SharedString::from(format!("diff-head-{key}")),
                        path,
                        counts: *counts,
                        unfolded: None,
                        wrap: Some((*is_wrapped, on_toggle_wrap)),
                        on_open_file,
                        on_toggle: None,
                        in_list: true,
                        holes,
                    },
                    &look,
                )
                .rounded_t(ui::corner::CARD);
                div().w_full().px(px(AROUND)).child(head).into_any_element()
            }
            DiffListRow::DiffEmpty {
                message,
                standalone,
            } => div()
                .w_full()
                .px(px(AROUND))
                .when(!*standalone, |el| el.pb(px(8.)))
                .child(
                    div()
                        .px(px(12.))
                        .py(px(10.))
                        .bg(look.panel)
                        .rounded_b(ui::corner::CARD)
                        .text_size(ui::text::CONTROL)
                        .text_color(look.quiet)
                        .child(*message),
                )
                .into_any_element(),
            DiffListRow::DiffHunkHeader {
                diff_idx,
                file_id,
                hunk_idx,
                is_first_hunk,
                ..
            } => {
                let Some(diff) = diffs.get(*diff_idx as usize) else {
                    return div().into_any_element();
                };
                let ctx_id = hunk_ctx_element_id(*file_id, *hunk_idx);
                div()
                    .w_full()
                    .px(px(AROUND))
                    .child(code::render_hunk_header(
                        diff,
                        *hunk_idx as usize,
                        ctx_id,
                        *is_first_hunk,
                        true,
                        holes,
                        &look,
                    ))
                    .into_any_element()
            }
            DiffListRow::DiffLine {
                diff_idx,
                file_id,
                hunk_idx,
                line_idx,
                doc_order,
                is_first_in_hunk,
                is_last_in_hunk,
                ..
            } => {
                let Some(diff) = diffs.get(*diff_idx as usize) else {
                    return div().into_any_element();
                };
                let line_id = line_element_id(*file_id, *hunk_idx, *line_idx);
                let line = code::render_diff_line(
                    diff,
                    *hunk_idx as usize,
                    *line_idx as usize,
                    line_id,
                    *doc_order,
                    wrap,
                    scroll_x,
                    &look,
                );
                let diff_for_menu = diff.clone();
                let left_path = diff.path.clone();
                let left_owner = entity.entity_id();
                let menu_entity = entity.clone();
                let hunk_ix = *hunk_idx as usize;
                let line_ix = *line_idx as usize;
                div()
                    .w_full()
                    .px(px(AROUND))
                    .child(
                        div()
                            .w_full()
                            .bg(look.panel)
                            .when(*is_first_in_hunk, |el| el.pt(px(4.)))
                            .when(*is_last_in_hunk, |el| el.pb(px(4.)))
                            .child(line)
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                reply_menu::set_active_code_selection(left_owner, &left_path, cx);
                            })
                            .on_mouse_down(MouseButton::Right, move |event, window, cx| {
                                let selected = if reply_menu::is_active_code_selection(
                                    menu_entity.entity_id(),
                                    &diff_for_menu.path,
                                    cx,
                                ) {
                                    TextSelection::selected_text(window, cx)
                                } else {
                                    String::new()
                                };
                                let Some((reply_to, copy)) =
                                    diff_for_menu.build_reply(&selected, hunk_ix, line_ix)
                                else {
                                    return;
                                };
                                window.prevent_default();
                                cx.stop_propagation();
                                let thread = menu_entity.read(cx).thread;
                                let reply_entity = menu_entity.clone();
                                let copy_entity = menu_entity.clone();
                                let lines = reply_menu::menu_lines(
                                    reply_to,
                                    copy,
                                    move |reply_to, _, cx| {
                                        reply_entity.update(cx, |_, cx| {
                                            cx.emit(CardEvent::ReplyTo { thread, reply_to });
                                        });
                                    },
                                    move |text, _, cx| {
                                        copy_entity.update(cx, |_, cx| {
                                            cx.emit(CardEvent::Copy(text));
                                        });
                                    },
                                );
                                menu_entity.update(cx, |_, cx| {
                                    cx.emit(CardEvent::ShowMenu {
                                        title: "",
                                        at: event.position,
                                        lines,
                                    });
                                });
                            }),
                    )
                    .into_any_element()
            }
            DiffListRow::DiffCardFooter { standalone } => div()
                .w_full()
                .px(px(AROUND))
                .when(!*standalone, |el| el.pb(px(8.)))
                .child(div().h(px(4.)).bg(look.panel).rounded_b(ui::corner::CARD))
                .into_any_element(),
            DiffListRow::UnfoldedLoading { is_slow } => div()
                .w_full()
                .px(px(AROUND))
                .pb(px(8.))
                .child(if *is_slow {
                    div()
                        .px(px(12.))
                        .py(px(10.))
                        .bg(look.panel)
                        .rounded_b(ui::corner::CARD)
                        .text_size(ui::text::CONTROL)
                        .text_color(look.quiet)
                        .child(ui::busy("Loading", cx))
                } else {
                    div().h(px(36.)).bg(look.panel).rounded_b(ui::corner::CARD)
                })
                .into_any_element(),
            DiffListRow::UnfoldedError { card_key, why } => div()
                .w_full()
                .px(px(AROUND))
                .pb(px(8.))
                .child(
                    div()
                        .bg(look.panel)
                        .rounded_b(ui::corner::CARD)
                        .child(render_unfolded_error(entity, card_key, why, cx)),
                )
                .into_any_element(),
            DiffListRow::UnfoldedOther {
                card_key,
                open,
                looked,
            } => {
                let Saw::View(other) = &looked.is else {
                    return div().into_any_element();
                };
                let other = other.as_ref().clone();
                let nested = Seen {
                    from: looked.from.clone(),
                    at: Some(open.clone()),
                };
                let previous = self.unfolded_seen.replace(nested);
                let rendered = {
                    let mut host = PanelViewHost::new(self, entity, holes.clone(), spots.clone());
                    view::render_view(&mut host, &other, format!("{card_key}.view"), window, cx)
                };
                self.unfolded_seen = previous;
                div()
                    .w_full()
                    .px(px(AROUND))
                    .pb(px(8.))
                    .child(
                        div()
                            .p(px(12.))
                            .bg(look.panel)
                            .rounded_b(ui::corner::CARD)
                            .child(rendered),
                    )
                    .into_any_element()
            }
            DiffListRow::NoMatches => div()
                .w_full()
                .px(px(AROUND))
                .child(ui::quiet("Nothing matches.", cx))
                .into_any_element(),
            DiffListRow::BottomPad => div().w_full().h(px(12.)).into_any_element(),
        }
    }
}

fn render_unfolded_error(
    entity: Entity<PanelView>,
    card_key: &str,
    why: &str,
    cx: &App,
) -> AnyElement {
    let look = look(cx);
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(12.))
        .py(px(10.))
        .text_size(ui::text::CONTROL)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(look.quiet)
                .child(ui::sentence(why)),
        )
        .child(
            div()
                .id(SharedString::from(format!("retry-{card_key}")))
                .role(Role::Button)
                .named("Try again")
                .tab_index(0)
                .cursor_pointer()
                .px(px(8.))
                .py(px(4.))
                .rounded(ui::corner::CONTROL)
                .text_size(ui::text::NOTE)
                .text_color(look.text)
                .bg(look.raise)
                .hover(|s| s.bg(look.raise_2))
                .ring(look.focus)
                .child("Try again")
                .on_click(move |_, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.unfolded_views.asks_again();
                        cx.notify();
                    });
                }),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{DiffList, DiffListRow, diff_row_slice, flush_preamble, select_active_unfolded};
    use meh_proto::ui::View;
    use serde_json::json;

    #[test]
    fn diff_row_slice_isolates_middle_change() {
        let old = [1, 2, 3, 4, 5];
        let new = [1, 2, 30, 31, 32, 4, 5];
        assert_eq!(diff_row_slice(&old, &new), (2..3, 2..5));

        let same = [1, 2, 3];
        assert_eq!(diff_row_slice(&same, &same), (3..3, 3..3));

        let removed = [1, 2, 5];
        assert_eq!(diff_row_slice(&old, &removed), (2..4, 2..2));
    }

    #[test]
    fn select_active_unfolded_prioritizes_files_near_viewport() {
        let files: Vec<_> = (0..100)
            .map(|i| json!({"change": format!("f{i}.rs")}))
            .collect();
        let spans: Vec<_> = files
            .iter()
            .enumerate()
            .map(|(i, v)| (v.clone(), i * 10..i * 10 + 10))
            .collect();

        let active = select_active_unfolded(&files, &spans, 500..530, 5);
        assert_eq!(active.len(), 5);
        assert!(active.contains(&json!({"change": "f51.rs"})));
        assert!(active.contains(&json!({"change": "f50.rs"})));
        assert!(active.contains(&json!({"change": "f52.rs"})));
    }

    #[test]
    fn horizontal_scroll_clamps_and_resets() {
        use gpui_kit::{
            ListAlignment, ListState, component::scroll::ScrollbarHandle as _, point, px,
        };

        let list = ListState::new(0, ListAlignment::Top, px(200.));
        let scroll = super::HorizontalScroll::new(list);
        scroll.set_content_width(px(800.));
        assert_eq!(scroll.scroll_x(), px(0.));

        assert!(scroll.scroll_by(px(-250.)));
        assert_eq!(scroll.scroll_x(), px(250.));

        assert!(scroll.scroll_by(px(-1000.)));
        assert_eq!(scroll.scroll_x(), px(800.));

        assert!(!scroll.scroll_by(px(-10.)));
        assert!(scroll.scroll_by(px(900.)));
        assert_eq!(scroll.scroll_x(), px(0.));

        scroll.set_offset(point(px(-120.), px(0.)));
        assert_eq!(scroll.scroll_x(), px(120.));
        scroll.set_content_width(px(60.));
        assert_eq!(scroll.scroll_x(), px(60.));
        scroll.sync_viewport_width(px(100.));
        assert_eq!(scroll.scroll_x(), px(0.));
        scroll.reset();
        assert_eq!(scroll.scroll_x(), px(0.));
    }

    #[test]
    fn reset_for_navigation_clears_pending_scroll_and_sync_tracks_logical_top() {
        use gpui_kit::{ListOffset, point, px};
        use std::collections::HashMap;

        let mut diff_list = DiffList::default();
        diff_list.set_pending_scroll(point(px(0.), px(-400.)));
        diff_list.reset_for_navigation();
        assert!(diff_list.pending_scroll.get().is_none());

        let rows: Vec<DiffListRow> = (0..100).map(|_| DiffListRow::BottomPad).collect();
        diff_list.sync_rows(rows, Vec::new(), &HashMap::new(), 0);
        diff_list.list.scroll_to(ListOffset {
            item_ix: 60,
            offset_in_item: px(0.),
        });
        diff_list.sync_visible_from_list();
        assert_eq!(diff_list.visible_range.get(), (60, 100));
    }

    #[test]
    fn consecutive_preamble_views_stay_grouped_in_a_column() {
        let mut pending = vec![
            (
                "k.0".to_owned(),
                View::Heading {
                    text: "One".to_owned(),
                },
            ),
            (
                "k.1".to_owned(),
                View::Quiet {
                    text: "Two".to_owned(),
                },
            ),
        ];
        let mut rows = Vec::new();
        flush_preamble(&mut pending, &mut rows);
        assert!(pending.is_empty());
        assert_eq!(rows.len(), 1);
        assert!(matches!(
            &rows[0],
            DiffListRow::Preamble {
                view: View::Column { children },
                ..
            } if children.len() == 2
        ));
    }

    #[test]
    fn list_state_splices_50k_rows_incrementally() {
        use super::push_diff_rows;
        use crate::panel::code::PreparedDiff;
        use std::{collections::HashMap, rc::Rc};

        let mut raw = String::from("@@ -1,5000 +1,5000 @@\n");
        for i in 0..5000 {
            raw.push_str(&format!("+let line_{i} = {i};\n"));
        }
        let prepared = Rc::new(PreparedDiff::new("big.rs", &raw));

        let mut diff_list = DiffList::default();
        let mut rows = Vec::new();
        let mut diffs = Vec::new();
        for file in 1..=10 {
            push_diff_rows(
                &mut rows,
                &mut diffs,
                prepared.clone(),
                file as u64,
                file,
                false,
            );
        }
        let total_rows = rows.len();
        assert!(total_rows > 50_000);
        diff_list.sync_rows(rows.clone(), diffs.clone(), &HashMap::new(), 0);
        assert_eq!(diff_list.list.item_count(), total_rows);

        let mut rows_after_collapse = Vec::new();
        let mut diffs_after_collapse = Vec::new();
        rows_after_collapse.push(DiffListRow::NoMatches);
        for file in 2..=10 {
            push_diff_rows(
                &mut rows_after_collapse,
                &mut diffs_after_collapse,
                prepared.clone(),
                file as u64,
                file,
                false,
            );
        }
        let (old_range, new_range) = diff_row_slice(&rows, &rows_after_collapse);
        assert_eq!(old_range.start, 0);
        assert_eq!(old_range.len(), 5002);
        assert_eq!(new_range.len(), 1);
        diff_list.sync_rows(
            rows_after_collapse,
            diffs_after_collapse,
            &HashMap::new(),
            0,
        );
        assert_eq!(diff_list.list.item_count(), total_rows - 5001);
    }
}
