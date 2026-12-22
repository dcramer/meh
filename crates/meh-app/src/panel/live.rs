use crate::{look::look, names, over::Line, shell::Shell, ui};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_link::api::Button;

impl Shell {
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
        let icons = buttons.into_iter().map(|it| self.render_press(it, cx));
        let icons: Vec<_> = icons.collect();
        let has_picture = |screen: &Entity<_>| {
            let screen: &crate::screen::Screen = screen.read(cx);
            screen.has_picture()
        };
        let has_picture = self.side.screen.as_ref().is_some_and(has_picture);
        let takes = "Add a picture to your message";
        let takes = has_picture.then(|| {
            ui::icon_button("screen-picture", "camera", takes, &self.holes, cx).on_click(
                cx.listener(|shell, _, window, cx| {
                    let screen = shell.side.screen.as_ref();
                    if let Some(picture) = screen.and_then(|it| it.read(cx).picture()) {
                        shell.side.wide = false;
                        shell.attach_picture(&picture, window, cx);
                    }
                }),
            )
        });
        let points = its.is_some_and(|it| it.points);
        let points = points.then(|| self.render_points(cx));
        let address = self.side.screen.as_ref();
        let address = address.and_then(|it| it.read(cx).field.clone());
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
                None => bar.child(div().flex_1()).children(icons),
            })
            .children(points)
            .children(takes);
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(12.))
            .pb(px(12.))
            .child(bar)
            .child(div().flex_1().min_h_0().children(self.side.screen.clone()))
            .into_any_element()
    }

    fn render_points(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let screen = self.side.screen.clone();
        let is_pointing = screen.as_ref().is_some_and(|it| it.read(cx).is_pointing());
        let look = look(cx);
        let (label, tone) = match is_pointing {
            true => ("Stop pointing", look.text),
            false => ("Point at something", look.quiet),
        };
        let icon = ui::icon("square-dashed-mouse-pointer").text_color(tone);
        ui::icon_button_with(icon, "screen-points", label, &self.holes, cx)
            .when(is_pointing, |button| button.bg(look.raise_3))
            .on_click(move |_, window, cx| {
                if let Some(screen) = &screen {
                    screen.update(cx, |it, cx| it.points(!is_pointing, window, cx));
                }
            })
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
            screen.update(cx, |screen, cx| screen.press(button, choice, cx));
        }
    }

    fn render_press(&self, button: Button, cx: &mut Context<Self>) -> AnyElement {
        let id = SharedString::from(format!("screen-{}", button.id));
        let icon = Some(button.icon.as_str()).filter(|icon| ui::has_icon(icon));
        let icon = ui::icon(icon.unwrap_or("circle")).text_color(look(cx).quiet);
        ui::icon_button_with(icon, id.clone(), button.name.clone(), &self.holes, cx)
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
