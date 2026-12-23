use crate::{
    look::look,
    rows::Head,
    shell::{At, Shell},
    ui::{self, Weight, text},
};
use flate2::read::GzDecoder;
use gpui_kit::*;
use meh_client::words;
use meh_desktop::licenses::{
    BUILT_ON, Credit, DOWNLOADED, INSTALLED, Kind, Licenses, THEMES, TYPE,
};
use meh_link::release::Channel;
use std::sync::LazyLock;

pub fn changelog(of: Channel) -> &'static str {
    match of {
        Channel::Production => "https://github.com/dcramer/meh/releases?q=prerelease%3Afalse",
        Channel::Nightly | Channel::Dev => "https://github.com/dcramer/meh/releases",
    }
}

pub static LICENSES: LazyLock<Licenses> = LazyLock::new(|| {
    let packed = include_bytes!(concat!(env!("OUT_DIR"), "/licenses.gz"));
    let read = serde_json::from_reader(GzDecoder::new(&packed[..]));
    read.expect("build.rs packs a list that can be read")
});

impl Shell {
    pub fn render_credits(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let count = |kind, thing: &str| words::count(LICENSES.count(kind) as u64, thing);
        let all = format!(
            "And {} and {}.",
            count(Kind::Rust, "Rust crate"),
            count(Kind::Npm, "npm package")
        );
        let mut content = vec![
            Head::new("Credits")
                .below(self.at, &cx.weak_entity(), cx)
                .render(),
            text(
                "meh is a thin layer over other people's work. Thank you.",
                cx,
            )
            .into_any_element(),
            section("Built on", cx),
        ];
        content.extend(BUILT_ON.iter().map(|it| credit_row(it, cx)));
        content.push(section("Type", cx));
        content.extend(TYPE.iter().map(|it| credit_row(it, cx)));
        content.push(section("Themes", cx));
        content.extend(THEMES.iter().map(|it| credit_row(it, cx)));
        content.push(section("Models you can download", cx));
        content.extend(DOWNLOADED.iter().map(|it| credit_row(it, cx)));
        content.push(section(
            "Installed by meh if you don't have them, on their own terms",
            cx,
        ));
        content.extend(INSTALLED.iter().map(|it| credit_row(it, cx)));
        content.push(
            div()
                .pt(px(14.))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(text(all, cx).max_w_full())
                .child(
                    ui::button("all-licenses", "All licenses", Weight::Plain, cx).on_click(
                        cx.listener(|shell, _, window, cx| shell.go(At::Licenses, window, cx)),
                    ),
                )
                .into_any_element(),
        );
        content
    }
}

fn section(name: &'static str, cx: &App) -> AnyElement {
    div()
        .pt(px(14.))
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(look(cx).text)
        .child(name)
        .into_any_element()
}

fn credit_row(it: &Credit, cx: &App) -> AnyElement {
    let look = look(cx);
    div()
        .flex()
        .flex_wrap()
        .gap_x(px(16.))
        .gap_y(px(2.))
        .child(
            div()
                .flex_1()
                .min_w(px(230.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x(px(8.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(it.name))
                        .child(div().max_w_full().text_color(look.quiet).child(it.by)),
                )
                .child(ui::quiet(it.does, cx)),
        )
        .child(
            div()
                .flex_none()
                .text_size(ui::CONTROL)
                .text_color(look.quiet)
                .child(it.license),
        )
        .into_any_element()
}
