mod clicks;
mod leads;
mod looks;
pub mod numbers;
mod older;
mod pages;
#[cfg(test)]
mod tests;

use meh_link::api::{
    Index,
    views::{Inside, Place},
};
use meh_proto::{id::ThreadId, ui::MEHS_PANELS};

pub use clicks::{ClickIn, Clicks, Told};
pub use leads::{Leads, To, leads_to};
pub use meh_proto::ui::pick::{Line, Pick, Then};
pub use older::with_rows_for_graphs;

pub const FILE: &str = "file";
pub const CHANGE: &str = "change";

pub fn needs_a_newer_gateway(index: &Index) -> bool {
    index.views.is_none()
}

pub fn places(index: &Index, inside: Inside) -> impl Iterator<Item = &Place> {
    let all = index.views.iter().flatten();
    all.filter(move |its| its.inside == inside && index.state.shows(&its.extension))
}

pub fn place<'a>(index: &'a Index, extension: &str, inside: Inside) -> Option<&'a Place> {
    places(index, inside).find(|its| its.extension == extension)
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

pub(crate) fn is_still_there(index: &Index, tried: Option<&str>, panel: &str) -> bool {
    MEHS_PANELS.contains(&panel)
        || place(index, panel, Inside::Thread).is_some()
        || tried == Some(panel)
}
