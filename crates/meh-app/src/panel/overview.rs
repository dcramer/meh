use crate::{
    look::look,
    names::Named as _,
    shell::Shell,
    ui::{self, Ring as _, Weight},
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{Input, InputEvent, InputState},
    *,
};
use meh_client::{
    now_ms,
    tabs::{Key, Kind, Tab, Thing, address, local_port},
    words,
};
use meh_link::api::OnScreen;
use meh_proto::ui::{Glance, Tab as Plugin};
use serde_json::Value;

pub fn icon_of(plugin: &Plugin) -> &str {
    if plugin.icon.is_empty() {
        "puzzle"
    } else {
        &plugin.icon
    }
}

fn says(thing: &Thing, running: Option<u16>, now: u64) -> (String, String) {
    let ago = words::ago(thing.at_ms, now);
    let Kind::Page = thing.kind else {
        return (thing.kind.word().to_owned(), ago);
    };
    let Key::Page(url) = &thing.tab.key else {
        return (String::new(), ago);
    };
    let at = address(url);
    let more = if at == thing.tab.name { "" } else { at };
    let is_up = running.is_some() && local_port(url) == running;
    (
        more.to_owned(),
        if is_up { "Running".to_owned() } else { ago },
    )
}

impl Shell {
    fn address_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(field) = &self.side.address {
            return field.clone();
        }
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Open a port or a URL"));
        cx.subscribe_in(&field, window, |shell, field, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let typed = field.read(cx).value().to_string();
                field.update(cx, |field, cx| field.set_value("", window, cx));
                shell.open_page(&typed, window, cx);
            }
        })
        .detach();
        self.side.address = Some(field.clone());
        field
    }

    pub fn render_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let now = now_ms();
        let field = self.address_field(window, cx);
        let plugins: Vec<_> = self.side.plugins.iter().filter(|it| !it.below).collect();
        let running = plugins.iter().find_map(|it| it.url.as_deref());
        let running = running.and_then(local_port);
        let things: Vec<_> = self
            .side
            .things
            .newest_first()
            .enumerate()
            .map(|(at, thing)| self.render_thing(at, thing, running, now, cx))
            .collect();
        let screens = self.side.on_screen.clone().into_iter().enumerate();
        let screens = screens.map(|(at, it)| self.render_on_screen(at, &it, cx));
        let things: Vec<_> = screens
            .collect::<Vec<_>>()
            .into_iter()
            .chain(things)
            .collect();
        let is_shown = |plugin: &Plugin| {
            let mut shown = self.side.things.newest_first();
            plugin.url.as_ref().is_some_and(|url| {
                let port = local_port(url);
                shown.any(|thing| match &thing.tab.key {
                    Key::Page(page) => local_port(page) == port,
                    _ => false,
                })
            })
        };
        let has_more = |plugin: &Plugin| {
            plugin.glance.is_some() || plugin.url.is_some() || plugin.icon.is_empty()
        };
        let (full, empty): (Vec<&Plugin>, Vec<&Plugin>) = plugins
            .into_iter()
            .filter(|plugin| !is_shown(plugin))
            .partition(|plugin| has_more(plugin));
        let full: Vec<_> = full
            .into_iter()
            .map(|plugin| self.render_glance(plugin, cx))
            .collect();
        let empty: Vec<_> = empty
            .into_iter()
            .map(|plugin| {
                let id = plugin.id.clone();
                let name = SharedString::from(format!("empty-{id}"));
                ui::button(name, plugin.name.clone(), Weight::Quiet, cx)
                    .flex_row_reverse()
                    .h(px(28.))
                    .px(px(7.))
                    .text_color(look.quiet)
                    .child(
                        ui::icon(icon_of(plugin))
                            .size(px(14.))
                            .text_color(look.quiet),
                    )
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.open_tool(&id, Value::Null, window, cx);
                    }))
            })
            .collect();
        let view = self.side.view.clone();
        let trouble = self.side.trouble.clone();
        let key = self.side.tool().unwrap_or_default();
        let below = view.map(|view| {
            div()
                .border_t_1()
                .border_color(look.line)
                .pt(px(14.))
                .child(self.render_view(&view, key, window, cx))
        });
        let list = |rows: Vec<AnyElement>| div().flex().flex_col().mx(px(-8.)).children(rows);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div().flex_none().px(px(16.)).pb(px(12.)).child(
                    div()
                        .rounded(px(6.))
                        .bg(look.raise)
                        .px(px(8.))
                        .child(
                            Input::new(&field)
                                .appearance(false)
                                .aria_label("Open a port or a URL"),
                        )
                        .children(crate::names::spot("Open a port or a URL")),
                ),
            )
            .child(
                div()
                    .id("overview-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.side.scroll)
                    .vertical_scrollbar(&self.side.scroll)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .px(px(16.))
                            .pb(px(20.))
                            .when(!things.is_empty(), |body| {
                                body.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .child(ui::label(self.shown_by(cx), cx))
                                        .child(list(things)),
                                )
                            })
                            .when(!full.is_empty(), |body| body.child(list(full)))
                            .when(!empty.is_empty(), |body| {
                                body.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .child(ui::label("Nothing here yet", cx))
                                        .child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(4.))
                                                .mx(px(-8.))
                                                .children(empty),
                                        ),
                                )
                            })
                            .children(trouble.map(|trouble| ui::quiet(trouble, cx)))
                            .children(below),
                    ),
            )
            .into_any_element()
    }

    fn shown_by(&self, cx: &App) -> String {
        let profiles = &self.hub.read(cx).index.state.profiles;
        let profile = self.profile(cx).and_then(|id| profiles.get(&id));
        let agent = profile.map_or("The agent", |profile| profile.harness.short_name());
        format!("From {agent}")
    }

    fn render_thing(
        &self,
        at: usize,
        thing: &Thing,
        running: Option<u16>,
        now: u64,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (more, when) = says(thing, running, now);
        self.render_opens(("thing", at), thing.tab.clone(), more, when, cx)
    }

    fn render_on_screen(&self, at: usize, it: &OnScreen, cx: &mut Context<Self>) -> AnyElement {
        let when = "Open".to_owned();
        self.render_opens(
            ("on-screen", at),
            Tab::screen(it),
            it.about.clone(),
            when,
            cx,
        )
    }

    fn render_opens(
        &self,
        id: impl Into<ElementId>,
        tab: Tab,
        more: String,
        when: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = look(cx);
        line(id, tab.name.clone(), cx)
            .items_center()
            .h(px(32.))
            .child(ui::icon(&tab.icon).text_color(look.quiet))
            .child(
                div()
                    .flex_none()
                    .max_w(relative(0.6))
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(tab.name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(look.quiet)
                    .child(more),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(look.faint)
                    .child(when),
            )
            .on_click(
                cx.listener(move |shell, _, window, cx| shell.open_tab(tab.clone(), window, cx)),
            )
            .into_any_element()
    }

    fn render_glance(&self, plugin: &Plugin, cx: &mut Context<Self>) -> AnyElement {
        let look = look(cx);
        let Glance {
            says,
            counts,
            more,
            failed,
        } = match (&plugin.glance, &plugin.url) {
            (Some(glance), _) => glance.clone(),
            (None, Some(url)) => Glance::new("Running", address(url)),
            (None, None) => Glance::default(),
        };
        let id = plugin.id.clone();
        let counts = counts.map(|(added, removed)| {
            div()
                .flex()
                .gap(px(6.))
                .font_family(crate::look::MONO)
                .child(div().text_color(look.added).child(format!("+{added}")))
                .child(div().text_color(look.removed).child(format!("−{removed}")))
        });
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .child(plugin.name.clone()),
            )
            .when(failed, |head| head.child(ui::dot(look.failed).size(px(6.))))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .text_size(px(12.))
                    .text_color(look.quiet)
                    .child(says)
                    .children(counts),
            );
        line(
            SharedString::from(format!("plugin-{id}")),
            plugin.name.clone(),
            cx,
        )
        .py(px(6.))
        .child(ui::icon(icon_of(plugin)).mt(px(2.)).text_color(look.quiet))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(1.))
                .child(head)
                .when(!more.is_empty(), |body| {
                    body.child(div().truncate().text_color(look.quiet).child(more))
                }),
        )
        .on_click(cx.listener(move |shell, _, window, cx| {
            shell.open_tool(&id, Value::Null, window, cx);
        }))
        .into_any_element()
    }
}

fn line(id: impl Into<ElementId>, name: String, cx: &App) -> Stateful<Div> {
    let look = look(cx);
    div()
        .id(id.into())
        .role(Role::Button)
        .named(name)
        .tab_index(0)
        .flex()
        .gap(px(12.))
        .px(px(7.))
        .rounded(px(6.))
        .text_size(px(13.))
        .line_height(px(20.))
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .ring(look.focus)
}
