mod details;
mod work;

use self::work::Up;
use crate::{
    look::{Look, MONO, look},
    names::Named as _,
    shell::Shell,
    ui::{self, Ring as _},
};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::{
    now_ms,
    tabs::{Key, Kind, Tab, Thing, address},
    words,
};
use meh_link::api::OnScreen;
use meh_proto::{
    pr::PULL_REQUEST_PANEL,
    ui::{Glance, Tab as Plugin},
};
use serde_json::Value;

pub fn icon_of(plugin: &Plugin) -> &str {
    if plugin.icon.is_empty() {
        "puzzle"
    } else {
        &plugin.icon
    }
}

fn about(thing: &Thing) -> String {
    if let Some(used) = &thing.used {
        return used.about.clone();
    }
    let Kind::Page = thing.kind else {
        return thing.kind.word().to_owned();
    };
    let Key::Page(url) = &thing.tab.key else {
        return String::new();
    };
    let at = address(url);
    if at == thing.tab.name { "" } else { at }.to_owned()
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
                shell.side.asks_for_a_page = false;
                shell.open_page(&typed, window, cx);
            }
        })
        .detach();
        self.side.address = Some(field.clone());
        field
    }

    pub fn ask_for_a_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asks_already = self.side.asks_for_a_page && self.side.tabs.at.is_none();
        self.open_overview(window, cx);
        self.side.asks_for_a_page = !asks_already;
        if self.side.asks_for_a_page {
            let field = self.address_field(window, cx);
            field.update(cx, |field, cx| field.focus(window, cx));
        }
        cx.notify();
    }

    pub fn stops_asking_for_a_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let is_seen = self.is_side_open() && self.side.tabs.at.is_none();
        if !is_seen || !std::mem::take(&mut self.side.asks_for_a_page) {
            return false;
        }
        self.focus_main(window, cx);
        cx.notify();
        true
    }

    pub fn render_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let field = self.side.asks_for_a_page.then(|| {
            let field = self.address_field(window, cx);
            crate::names::field(
                "Open a port or a URL",
                ui::input(&field).aria_label("Open a port or a URL"),
            )
        });
        let up = self.what_is_up(cx);
        let changes = self.that_opens("change", cx).map(|it| it.id.clone());
        let has_a_place = |plugin: &&Plugin| {
            plugin.below
                || plugin.id == PULL_REQUEST_PANEL
                || plugin.url.is_some()
                || Some(&plugin.id) == changes.as_ref()
        };
        let others = self.side.plugins.iter().filter(|it| !has_a_place(it));
        let (say, tools): (Vec<_>, Vec<_>) = others.partition(|it| it.glance.is_some());
        let tools: Vec<_> = tools.into_iter().map(|it| render_button(it, cx)).collect();
        let say: Vec<_> = say.into_iter().map(|it| render_glance(it, cx)).collect();
        let work = self.render_work(changes.as_deref(), cx);
        let running = self.render_running(&up, cx);
        let made = self.render_made(&up, cx);
        let is_empty = work.is_none() && running.is_none() && made.is_none() && say.is_empty();
        let is_heard = self.side.heard.is_enough();
        let trouble = self.side.trouble.clone();
        let body = div()
            .flex()
            .flex_col()
            .gap(px(18.))
            .px(px(16.))
            .pb(px(18.))
            .children(field)
            .when(is_heard, |body| {
                body.when(!tools.is_empty(), |body| {
                    body.child(div().flex().flex_wrap().gap(px(6.)).children(tools))
                })
                .children(work)
                .children(running)
                .children(made)
                .when(!say.is_empty(), |body| body.child(list(say)))
                .when(is_empty, |body| {
                    let nothing = ui::quiet("Nothing to look at yet.", cx);
                    body.child(nothing.py(px(36.)).flex().justify_center())
                })
            })
            .children(trouble.map(|trouble| ui::quiet(trouble, cx)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("overview-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.side.scroll)
                    .vertical_scrollbar(&self.side.scroll)
                    .child(body),
            )
            .children(self.render_details(&up, window, cx))
            .into_any_element()
    }

    fn render_made(&self, up: &[Up], cx: &mut Context<Self>) -> Option<AnyElement> {
        let now = now_ms();
        let screens = self.side.on_screen.iter().enumerate();
        let screens = screens.map(|(at, it)| self.render_on_screen(at, it, cx));
        let is_up = |thing: &&Thing| up.iter().any(|up| up.opens.as_ref() == Some(&thing.tab));
        let mut rows: Vec<_> = screens.collect();
        let things = self.side.things.not_on(&self.side.on_screen);
        for (at, thing) in things.filter(|it| !is_up(it)).enumerate() {
            let (more, when) = (about(thing), words::ago(thing.at_ms, now));
            let mut tab = thing.tab.clone();
            if let Some(used) = &thing.used {
                tab.icon = self.icon_of_screens(&used.by, cx);
            }
            rows.push(self.render_opens(("thing", at), tab, more, when, cx));
        }
        (!rows.is_empty()).then(|| section(ui::label(self.shown_by(cx), cx), rows))
    }

    fn shown_by(&self, cx: &App) -> String {
        let profiles = &self.hub.read(cx).index.state.profiles;
        let profile = self.profile(cx).and_then(|id| profiles.get(&id));
        let agent = profile.map_or("The agent", |profile| profile.harness.short_name());
        format!("From {agent}")
    }

    fn render_on_screen(&self, at: usize, it: &OnScreen, cx: &mut Context<Self>) -> AnyElement {
        let when = "Live".to_owned();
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
            .child(name(tab.name.clone()))
            .child(quietly(more, &look))
            .child(note(when, &look))
            .on_click(
                cx.listener(move |shell, _, window, cx| shell.open_tab(tab.clone(), window, cx)),
            )
            .into_any_element()
    }
}

fn render_button(plugin: &Plugin, cx: &mut Context<Shell>) -> AnyElement {
    let look = look(cx);
    let id = plugin.id.clone();
    div()
        .id(SharedString::from(format!("tool-{id}")))
        .role(Role::Button)
        .named(plugin.name.clone())
        .tab_index(0)
        .flex()
        .flex_1()
        .min_w(px(110.))
        .items_center()
        .justify_center()
        .gap(px(7.))
        .h(px(32.))
        .px(px(9.))
        .rounded(px(6.))
        .bg(look.raise)
        .text_size(ui::CONTROL)
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .ring(look.focus)
        .child(
            ui::icon(icon_of(plugin))
                .size(px(14.))
                .text_color(look.quiet),
        )
        .child(div().min_w_0().truncate().child(plugin.name.clone()))
        .on_click(cx.listener(move |shell, _, window, cx| {
            shell.open_tool(&id, Value::Null, window, cx);
        }))
        .into_any_element()
}

fn render_glance(plugin: &Plugin, cx: &mut Context<Shell>) -> AnyElement {
    let look = look(cx);
    let Glance {
        says,
        counts,
        more,
        failed,
    } = plugin.glance.clone().unwrap_or_default();
    let id = plugin.id.clone();
    line(
        SharedString::from(format!("plugin-{id}")),
        plugin.name.clone(),
        cx,
    )
    .items_center()
    .min_h(px(32.))
    .child(ui::icon(icon_of(plugin)).text_color(look.quiet))
    .child(name(plugin.name.clone()))
    .child(quietly(more, &look))
    .when(failed, |row| row.child(ui::dot(look.failed)))
    .child(note(says, &look))
    .children(counts.map(|counts| added_and_removed(counts, &look)))
    .on_click(cx.listener(move |shell, _, window, cx| {
        shell.open_tool(&id, Value::Null, window, cx);
    }))
    .into_any_element()
}

fn section(head: impl IntoElement, rows: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(head)
        .child(list(rows))
        .into_any_element()
}

fn list(rows: Vec<AnyElement>) -> Div {
    div().flex().flex_col().mx(px(-8.)).children(rows)
}

fn name(name: String) -> Div {
    div()
        .flex_none()
        .max_w(relative(0.6))
        .truncate()
        .font_weight(FontWeight::MEDIUM)
        .child(name)
}

fn quietly(words: String, look: &Look) -> Div {
    let words = div().truncate().text_color(look.quiet).child(words);
    div().flex_1().min_w_0().child(words)
}

fn note(words: String, look: &Look) -> Div {
    div()
        .flex_none()
        .text_size(px(12.))
        .text_color(look.faint)
        .child(words)
}

fn added_and_removed((added, removed): (u32, u32), look: &Look) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(6.))
        .font_family(MONO)
        .text_size(px(12.))
        .child(div().text_color(look.added).child(format!("+{added}")))
        .child(div().text_color(look.removed).child(format!("−{removed}")))
}

fn row(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .gap(px(12.))
        .px(px(7.))
        .rounded(px(6.))
        .text_size(ui::CONTROL)
        .line_height(px(20.))
}

fn line(id: impl Into<ElementId>, name: String, cx: &App) -> Stateful<Div> {
    let look = look(cx);
    row(id)
        .role(Role::Button)
        .named(name)
        .tab_index(0)
        .cursor_pointer()
        .hover(|style| style.bg(look.raise_2))
        .ring(look.focus)
}
