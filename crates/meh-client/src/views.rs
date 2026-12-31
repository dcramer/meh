mod actions;
pub mod charts;
mod chrome;
mod dialog;
mod page_cache;
mod queries;
mod row_targets;
#[cfg(test)]
mod tests;

use meh_link::api::{
    Index,
    views::{Inside, Place},
};
use meh_proto::{
    extension::PageId,
    id::ThreadId,
    ui::{MEHS_PANELS, Row, View},
};

pub use actions::{ClickIn, Clicks, SharedDid};
pub use chrome::{
    MAX_SEGMENT_LABEL_CHARS, PageHistory, PageHistoryEntry, is_segmented_pick, updated_label,
};
pub use dialog::{
    DialogView, FOOTER_BUTTONS, FOOTER_BUTTONS_ON_A_PHONE, Footer, icon_beside_address,
};
pub use meh_proto::ui::select::{SelectAction, SelectControl, SelectOption};
pub use row_targets::{Leads, To, leads_to};

pub const FILE: &str = "file";
pub const CHANGE: &str = "change";

pub fn needs_a_newer_gateway(index: &Index) -> bool {
    index.views.is_none()
}

pub fn places(index: &Index, inside: Inside) -> impl Iterator<Item = &Place> {
    let all = index.views.iter().flatten();
    all.filter(move |its| its.inside == inside && index.state.shows(&its.extension))
}

pub fn place<'a>(
    index: &'a Index,
    extension: &str,
    page: Option<PageId>,
    inside: Inside,
) -> Option<&'a Place> {
    places(index, inside).find(|its| its.extension == extension && its.page == page)
}

pub fn is_in_thread(index: &Index, thread: ThreadId, panel: &str) -> bool {
    let its = index.threads.get(&thread);
    its.is_none_or(|its| index.state.panel_resources(panel, its.target).is_some())
}

pub fn what_opens<'a>(index: &'a Index, what: &str) -> Option<&'a str> {
    let mut all = places(index, Inside::Thread);
    let its = all.find(|its| its.opens.iter().any(|it| it == what));
    its.map(|its| its.extension.as_str())
}

pub fn is_being_tried(index: &Index, thread: ThreadId, panel: &str) -> bool {
    let its = index.threads.get(&thread);
    its.is_some_and(|its| its.summary.trying.is_some()) && meh_proto::extension::is_own(panel)
}

pub fn unfolding_rows(view: &View) -> Option<&[Row]> {
    let View::Rows { rows, .. } = view else {
        return None;
    };
    let is_a_change = |row: &Row| {
        let is_plain = row.trend.is_empty() && row.buttons.is_empty() && row.says.is_empty();
        row.counts.is_some() && row.open.is_some() && row.thread.is_none() && is_plain
    };
    (!rows.is_empty() && rows.iter().all(is_a_change)).then_some(rows)
}

pub(crate) fn is_still_there(index: &Index, tried: Option<&str>, panel: &str) -> bool {
    MEHS_PANELS.contains(&panel)
        || place(index, panel, None, Inside::Thread).is_some()
        || tried == Some(panel)
}
