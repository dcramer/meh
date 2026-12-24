use crate::{
    look::look,
    names,
    over::Line,
    shell::{At, Shell},
    ui,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_link::api::{Button, ICON_OF_SCREENS, OnScreen};
use meh_screens::sight::is_below;

impl Shell {
    pub(super) fn follow_screens(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_started(cx) {
            self.side.following = None;
            return self.see_screens(&[], window, cx);
        }
        let (Some(thread), Some(live)) = (self.side.thread, self.live(cx)) else {
            return;
        };
        if self.side.following.is_some() {
            return;
        }
        self.side.following = Some(cx.spawn_in(window, async move |shell, cx| {
            let mut screens = live.screens(thread);
            while let Some(heard) = screens.news.recv().await {
                let Ok(all) = heard else { continue };
                let seen = shell.update_in(cx, |shell, window, cx| {
                    shell.see_screens(&all, window, cx);
                });
                if seen.is_err() {
                    return;
                }
            }
        }));
    }

    pub(super) fn icon_of_screens(&self, by: &str, cx: &App) -> String {
        match self.tried(cx).filter(|its| its.extension == by) {
            Some(tried) if tried.icon_of_screens.is_empty() => ICON_OF_SCREENS.to_owned(),
            Some(tried) => tried.icon_of_screens.clone(),
            None => self.hub.read(cx).index.state.icon_of_screens(by),
        }
    }

    fn see_screens(&mut self, all: &[OnScreen], window: &mut Window, cx: &mut Context<Self>) {
        let all = all.iter().map(|it| {
            let icon = Some(it.icon.clone()).filter(|icon| ui::has_icon(icon));
            OnScreen {
                icon: icon.unwrap_or_else(|| self.icon_of_screens(&it.by, cx)),
                ..it.clone()
            }
        });
        self.side.on_screen = all.collect();
        if let Some(thread) = self.side.thread {
            let open = self.side.on_screen.iter().map(OnScreen::which).collect();
            self.page.update(cx, |page, _| page.has_open(thread, open));
        }
        for closed in self.side.tabs.shows(&self.side.on_screen) {
            self.shut_tab(&closed, window, cx);
        }
        self.sync_screen(window, cx);
        self.keep_tabs(cx);
        cx.notify();
    }

    pub(super) fn sync_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(screen) = self.side.screen.clone() else {
            return;
        };
        let is = screen.read(cx);
        let mut all = self.side.on_screen.iter();
        let its = all.find(|it| (&it.by, &it.id) == (&is.by, &is.id));
        if let Some(its) = its {
            screen.update(cx, |screen, cx| screen.is_now(its, window, cx));
        }
    }

    pub(super) fn render_screen(&self, by: &str, id: &str, cx: &mut Context<Self>) -> AnyElement {
        let mut all = self.side.on_screen.iter();
        let its = all.find(|it| it.by == by && it.id == id);
        let buttons = its.map(|it| it.buttons.clone()).unwrap_or_default();
        let is_above = |button: &Button| its.is_some_and(|its| !is_below(its, &button.id));
        let above = buttons.into_iter().filter(is_above);
        let lacks = its.and_then(|it| self.render_what_it_lacks(it, cx));
        let icons = above.map(|it| self.render_press(it, cx));
        let icons: Vec<_> = lacks.into_iter().chain(icons).collect();
        let about = its.map(|it| it.about.clone()).unwrap_or_default();
        let address = self.side.screen.as_ref();
        let address = address.and_then(|it| it.read(cx).address_field.clone());
        let address = address.map(|field| {
            names::field("Address", ui::input(&field).aria_label("Address"))
                .flex_1()
                .min_w_0()
        });
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .min_h(px(28.))
            .gap(px(4.))
            .map(|bar| match address {
                Some(address) => bar.children(icons).child(address),
                None => bar
                    .child(ui::quiet(about, cx).flex_1().min_w_0().truncate())
                    .children(icons),
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(12.))
            .child(bar)
            .child(div().flex_1().min_h_0().children(self.side.screen.clone()))
            .into_any_element()
    }

    fn render_what_it_lacks(&self, its: &OnScreen, cx: &mut Context<Self>) -> Option<AnyElement> {
        let index = &self.hub.read(cx).index;
        let words = index.what_a_screen_lacks(self.side.thread?, &its.by)?;
        let id = its.by.parse().ok()?;
        let sign = ui::icon("triangle-alert").text_color(look(cx).needs_you);
        let opens = cx.listener(move |shell, _, window, cx| {
            shell.go(At::ExtensionSettings(id), window, cx);
        });
        let button = ui::icon_button_with(sign, "screen-lacks", words, &self.holes, cx);
        Some(button.on_click(opens).into_any_element())
    }

    fn does_on_screen(
        &mut self,
        button: &str,
        choice: Option<&String>,
        say: Option<&String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(say) = say {
            self.side.wide = false;
            return self.say_below(say, window, cx);
        }
        if let Some(screen) = &self.side.screen {
            let (button, choice) = (button.to_owned(), choice.cloned());
            screen.update(cx, |screen, cx| screen.press(button, choice, window, cx));
        }
    }

    fn render_press(&self, button: Button, cx: &mut Context<Self>) -> AnyElement {
        let id = SharedString::from(format!("screen-{}", button.id));
        let icon = Some(button.icon.as_str()).filter(|icon| ui::has_icon(icon));
        let (icon, name) = (icon.unwrap_or("circle"), button.name.clone());
        ui::icon_toggle(id.clone(), icon, name, button.on, &self.holes, cx)
            .child(self.spots.record(id.clone().into()))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if button.choices.is_empty() {
                    return shell.does_on_screen(&button.id, None, button.say.as_ref(), window, cx);
                }
                let at = shell.spots.menu(id.clone());
                shell.show_choices(&button, at, window, cx);
            }))
            .into_any_element()
    }

    fn show_choices(
        &mut self,
        button: &Button,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lines = button.choices.iter().map(|it| {
            let (button, it) = (button.id.clone(), it.clone());
            Line::new(it.name.clone(), move |shell, window, cx| {
                shell.does_on_screen(&button, Some(&it.id), it.say.as_ref(), window, cx);
            })
        });
        self.show_menu(at, lines.collect(), window, cx);
    }
}
