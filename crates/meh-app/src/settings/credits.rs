mod shirt;

use crate::{
    rows::Head,
    shell::{At, Shell},
    theme::{SLAB, look},
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_client::credits::{Columns, Credits, Face, Star, credits};

const WIDEST: f32 = 600.;
const WIDEST_ROW_OF_A_FEW: f32 = 380.;
const HEADLINE_ON_ONE_LINE: f32 = 496.;
const ABOVE_A_SECTION: Pixels = px(40.);
const BELOW_ITS_NAME: Pixels = px(18.);

impl Shell {
    pub fn render_credits(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let room = self.room_on_a_page(window).min(WIDEST);
        let columns = Columns::within(room);
        let all = credits(&look(cx).its);
        let further = ui::icon("chevron-right")
            .size(px(14.))
            .text_color(look(cx).quiet);
        let licenses = ui::button("all-licenses", all.all_licenses, Weight::Quiet, cx)
            .font_weight(FontWeight::SEMIBOLD)
            .child(further)
            .on_click(cx.listener(|shell, _, window, cx| shell.go(At::Licenses, window, cx)));
        let head = Head::new("Credits")
            .below(self.at, &cx.weak_entity(), cx)
            .render();
        let page = div()
            .w_full()
            .max_w(px(WIDEST))
            .mx_auto()
            .pt(px(16.))
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .child(opening(&all, room, cx))
            .child(section("Starring", cx))
            .child(a_few(all.starring.iter().map(|it| star(it, cx))))
            .child(section("Crew", cx))
            .child(crew(&all, columns, cx))
            .child(section("Wardrobe", cx))
            .child(wardrobe(&all, columns, cx))
            .child(section("Lettering", cx))
            .child(a_few(all.lettering.iter().map(|it| lettering(it, cx))))
            .child(div().pt(ABOVE_A_SECTION).child(licenses));
        vec![head, page.into_any_element()]
    }
}

fn slab(size: Pixels) -> Div {
    div()
        .font_family(SLAB)
        .font_weight(FontWeight::EXTRA_BOLD)
        .text_size(size)
}

fn small(words: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_size(ui::text::NOTE)
        .line_height(px(16.))
        .text_color(look(cx).quiet)
        .child(words.into())
}

fn name(words: &'static str) -> Div {
    div()
        .text_size(ui::text::LABEL)
        .line_height(px(18.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(words)
}

fn section(name: &'static str, cx: &App) -> Div {
    slab(px(16.))
        .line_height(px(22.))
        .pt(ABOVE_A_SECTION)
        .pb(BELOW_ITS_NAME)
        .text_color(look(cx).text)
        .child(name)
}

fn opening(all: &Credits, room: f32, cx: &App) -> Div {
    let [first, second] = all.headline;
    let headline = slab(px(34.)).line_height(px(40.)).pt(px(16.)).pb(px(14.));
    let headline = match room >= HEADLINE_ON_ONE_LINE {
        true => headline.child(format!("{first} {second}")),
        false => headline.child(first).child(second),
    };
    div()
        .flex()
        .flex_col()
        .items_center()
        .child(
            ui::icon(meh_client::icons::MEH)
                .size(px(44.))
                .text_color(look(cx).text),
        )
        .child(headline.text_color(look(cx).text))
        .child(ui::quiet(all.thanks, cx))
}

fn a_few(all: impl Iterator<Item = Div>) -> Div {
    div()
        .w_full()
        .max_w(px(WIDEST_ROW_OF_A_FEW))
        .flex()
        .gap(px(8.))
        .children(all.map(|it| it.flex_1().min_w_0().flex().flex_col().items_center()))
}

fn star(it: &Star, cx: &App) -> Div {
    let icon = ui::icon(&it.icon).size(px(26.)).text_color(look(cx).text);
    div()
        .child(icon)
        .child(name(it.name).pt(px(8.)))
        .child(small(it.by, cx))
}

fn lettering(it: &Face, cx: &App) -> Div {
    let specimen = match it.is_slab {
        true => slab(px(26.)),
        false => div().text_size(px(28.)).font_weight(FontWeight::SEMIBOLD),
    };
    div()
        .child(specimen.line_height(px(36.)).child(it.name))
        .child(small(it.by, cx).pt(px(4.)))
}

fn crew(all: &Credits, columns: Columns, cx: &App) -> Div {
    let rows = all.crew.chunks(columns.crew.into()).map(|row| {
        div().flex().gap(px(16.)).children(row.iter().map(|it| {
            div()
                .flex_1()
                .min_w_0()
                .child(small(it.job, cx).pb(px(2.)).font_weight(FontWeight::MEDIUM))
                .children(it.projects.iter().map(|project| name(project)))
                .child(small(it.by, cx).pt(px(2.)))
        }))
    });
    div().w_full().flex().flex_col().gap(px(24.)).children(rows)
}

fn wardrobe(all: &Credits, columns: Columns, cx: &App) -> Div {
    let rows = all.wardrobe.chunks(columns.wardrobe.into()).map(|row| {
        div()
            .relative()
            .child(shirt::rail(all.shirt, all.rail))
            .child(div().relative().flex().children(row.iter().map(|it| {
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(shirt::shirt(it, all.shirt))
                    .child(name(it.name).pt(px(6.)))
                    .child(small(it.by, cx).min_h(px(16.)))
            })))
    });
    div().w_full().flex().flex_col().gap(px(20.)).children(rows)
}
