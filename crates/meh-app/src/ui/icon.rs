use crate::{logos, theme::AppTheme};
use gpui_kit::*;
use meh_client::harness::agent_icon;
use meh_proto::{pr::display::Tone, profile::Harness};
use std::{collections::BTreeSet, sync::Mutex};

pub fn has_icon(name: &str) -> bool {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
    let is_name = !name.is_empty() && name.chars().all(is_plain);
    is_name && (logos::brought(name).is_some() || logos::is_in_the_app(name))
}

pub fn known_icon(name: &str) -> &'static str {
    static KNOWN: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    if !has_icon(name) {
        return meh_client::icons::UNKNOWN;
    }
    let mut known = KNOWN.lock().unwrap();
    if let Some(icon) = known.get(name) {
        return icon;
    }
    let icon: &'static str = Box::leak(name.into());
    known.insert(icon);
    icon
}

pub fn icon(name: &str) -> Svg {
    let drawing = match logos::brought(name) {
        Some(brought) => svg().data(&brought),
        None => svg().path(SharedString::from(format!("icons/{name}.svg"))),
    };
    drawing.size(px(16.)).flex_none()
}

pub fn pr(name: &'static str, tone: Tone, look: &AppTheme) -> Svg {
    icon(name).text_color(look.tone(tone))
}

pub fn dot(colour: Rgba) -> Div {
    div().size(px(8.)).rounded_full().bg(colour)
}

pub fn unread_color(unread: meh_proto::ui::PageUnread, look: &AppTheme) -> Rgba {
    match unread.tone {
        None | Some(meh_proto::ui::Tone::Unknown) => look.news,
        Some(meh_proto::ui::Tone::Warn) => look.needs_you,
        Some(meh_proto::ui::Tone::Bad) => look.failed,
        Some(meh_proto::ui::Tone::Good) => look.added,
    }
}

pub const AGENT: Pixels = px(15.);

pub fn agent(harness: Harness, look: &AppTheme) -> Svg {
    icon(&agent_icon(harness)).size(AGENT).text_color(look.code)
}

pub fn stop_mark(colour: Rgba) -> Div {
    div().size(px(10.)).rounded(px(2.)).bg(colour)
}
