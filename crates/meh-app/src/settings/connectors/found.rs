use crate::{
    look::look,
    names::Named as _,
    rows::{CORNER, Head, chevron, group, section_of},
    settings::search::Search,
    shell::{At, Shell},
    ui::{self, Ring as _},
};
use gpui_kit::*;
use meh_client::connectors::{Offer, by_source};
use std::collections::BTreeSet;

pub const SEARCH: &str = "found connectors";
const TITLE: &str = "Found on your devices";
const RING: f32 = 1.;

pub(super) fn is_match(search: &Search, it: &Offer) -> bool {
    let (says, host, needs) = (it.says(), &it.is.leads_to, it.needs_first());
    let about = [
        Some(&*says),
        Some(host.as_str()),
        needs.as_deref(),
        it.only_for.as_deref(),
    ];
    search.finds(&it.is.name, &about)
}

fn names_of(offers: &[Offer]) -> String {
    let mut seen = BTreeSet::new();
    let names = offers.iter().map(|offer| offer.is.name.as_str());
    let names = names.filter(|name| seen.insert(*name));
    names.collect::<Vec<_>>().join(", ")
}

impl Shell {
    pub(super) fn says_where_from(&self, offer: &Offer) -> Option<String> {
        let source = offer.source.as_ref();
        let source = source.filter(|_| self.at != At::FoundConnectors)?;
        Some(format!("from {}", source.words()))
    }

    pub(super) fn line_to_found(&self, found: &[Offer], cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let names = SharedString::from(names_of(found));
        div()
            .id("found-on-devices")
            .role(Role::Link)
            .named(TITLE)
            .aria_description(names.clone())
            .relative()
            .tab_index(0)
            .w_full()
            .h(px(40.))
            .mt(px(-18.))
            .flex()
            .items_center()
            .gap(px(10.))
            .pl(px(16. - RING))
            .pr(px(16. - RING))
            .rounded(CORNER)
            .text_size(ui::CONTROL)
            .cursor_pointer()
            .hover(|style| style.bg(look.raise))
            .ring(look.focus)
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.go(At::FoundConnectors, window, cx);
            }))
            .child(div().flex_none().child(TITLE))
            .child(ui::quiet(names, cx).flex_1().min_w_0().truncate())
            .child(chevron(cx).flex_none())
            .into_any_element()
    }

    pub(super) fn render_found_matches(
        &self,
        found: Vec<Offer>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = self.columns(window);
        let found = self.render_cells(found, columns, window, cx);
        section_of(TITLE, div(), found)
    }

    pub fn render_found_connectors(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let shown = self.shown_connectors(cx);
        let cover = self.cover(&shown, window, cx);
        let mut found = shown.found;
        let has_none = found.is_empty();
        let search = self.search_for(SEARCH, "Search what was found", found.len(), window, cx);
        found.retain(|it| is_match(&search, it));
        let where_it_goes = self.where_it_goes(cx).filter(|_| !has_none);
        let head = Head::new(TITLE).below(self.at, &cx.weak_entity(), cx);
        let head = match where_it_goes {
            Some(pick) => head.action(pick),
            None => head,
        };
        let mut content = vec![head.render()];
        content.extend(search.field);
        let added = shown.yours.into_iter().filter(|it| self.is_new(it.id));
        let added = added.map(|it| self.render_connector_line(it, window, cx));
        let added: Vec<_> = added.collect();
        if !added.is_empty() {
            content.push(group(added));
        }
        if has_none {
            let all = || ui::quiet("That's all of them.", cx).into_any_element();
            content.push(self.why_no_offers(cx).unwrap_or_else(all));
        } else if found.is_empty() {
            content.push(ui::nothing_found(cx));
        }
        let groups = by_source(found).into_iter().map(|(source, offers)| {
            let offers = self.render_cells(offers, 1, window, cx);
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(ui::quiet(source.title(), cx))
                .child(offers)
        });
        let groups: Vec<_> = groups.collect();
        if !groups.is_empty() {
            let groups = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(22.))
                .children(groups);
            content.push(groups.into_any_element());
        }
        content.extend(cover);
        content
    }
}
