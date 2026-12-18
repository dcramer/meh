use super::Key;
use crate::{
    groups::PickGroup,
    look::look,
    names::Named as _,
    rows::{chevron, grid, panel, section_of},
    shell::{At, Shell},
    ui::{self, Ring as _},
};
use gpui_kit::*;
use meh_client::connectors::{Offer, Shown};
use meh_link::place;
use std::rc::Rc;

const WIDE_ENOUGH_FOR_TWO: f32 = 560.;

impl Shell {
    pub(super) fn render_offers(
        &self,
        title: &'static str,
        offers: Vec<Offer>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let columns = match self.room_on_a_page(window) >= WIDE_ENOUGH_FOR_TWO {
            true => 2,
            false => 1,
        };
        let cells = offers.into_iter().map(|offer| self.render_offer(offer, cx));
        let cells: Vec<_> = cells.collect();
        let beside = div().children(self.where_it_goes(cx));
        section_of(title, beside, grid(cells, columns))
    }

    pub(super) fn where_it_goes(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = self.fields.connectors.adds_to.clone();
        if now.is_none() && place::groups(&self.hub.read(cx).index.state).is_empty() {
            return None;
        }
        let words = match &now {
            Some(group) => format!("For {group}"),
            None => "For every project".to_owned(),
        };
        let pick: PickGroup = Rc::new(|shell, group, cx| {
            shell.fields.connectors.adds_to = group;
            cx.notify();
        });
        let select = ui::select("adds-to", None, words, &self.spots, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                let at = shell.spots.menu("adds-to");
                let lines = shell.group_lines(now.as_ref(), "For every project", &pick, cx);
                shell.show_menu_of("groups", at, lines, window, cx)
            },
        ));
        Some(select.into_any_element())
    }

    fn render_offer(&self, offer: Offer, cx: &mut Context<Self>) -> Div {
        let name = offer.name.clone();
        let words = cell_words(&name, ui::quiet(offer.about.clone(), cx));
        if offer.has_a_page() {
            let open = cx.listener(|shell, _, window, cx| shell.go(At::GitHub, window, cx));
            return cell(cx).child(
                opening(name, cx)
                    .on_click(open)
                    .child(words)
                    .child(under_the_icons(chevron(cx))),
            );
        }
        let group = offer.group.clone().map(|group| ui::tag(group, true, cx));
        let id = SharedString::from(format!("add-{name}"));
        let add = ui::icon_button(id, "plus", format!("Add {name}"), &self.holes, cx).on_click(
            cx.listener(move |shell, _, window, cx| shell.add_offered(&offer, window, cx)),
        );
        cell(cx).child(inside().child(words).children(group).child(add))
    }

    pub(super) fn add_offered(
        &mut self,
        offer: &Offer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Shown { offers, github, .. } = self.shown_connectors(cx);
        if !offers.iter().chain(&github.offers).any(|it| it == offer) {
            return;
        }
        let Offer {
            name,
            server,
            found,
            group,
            ..
        } = offer.clone();
        let group = group.or_else(|| self.fields.connectors.adds_to.clone());
        let key = found.map_or(Key::None, Key::Found);
        self.set_up_connector(name, server, group, key, window, cx);
    }
}

fn cell(cx: &App) -> Div {
    panel(cx).p(px(0.)).items_stretch()
}

const RING: f32 = 1.;

fn inside() -> Div {
    div()
        .w_full()
        .min_h(px(58.))
        .flex()
        .items_center()
        .gap(px(10.))
        .pl(px(16.))
        .pr(px(12.))
        .py(px(8.))
}

fn opening(name: String, cx: &App) -> Stateful<Div> {
    let look = look(cx);
    inside()
        .id(SharedString::from(format!("open-{name}")))
        .role(Role::Link)
        .named(name)
        .relative()
        .tab_index(0)
        .pl(px(16. - RING))
        .pr(px(12. - RING))
        .py(px(8. - RING))
        .rounded(px(10.))
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .ring(look.focus)
}

fn under_the_icons(chevron: Svg) -> Div {
    div()
        .flex()
        .flex_none()
        .size(px(28.))
        .items_center()
        .justify_center()
        .child(chevron)
}

fn cell_words(name: &str, detail: impl IntoElement) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(1.))
        .text_size(px(13.))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .truncate()
                .child(name.to_owned()),
        )
        .child(div().line_height(relative(1.45)).child(detail))
}
