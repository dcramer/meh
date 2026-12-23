use crate::{names, over::Line, shell::Shell, ui};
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
        let is_below = |button: &Button| {
            let below = its.map(|it| [it.follow.as_ref(), it.whole.as_ref()]);
            below.is_some_and(|below| below.contains(&Some(&button.id)))
        };
        let above = buttons.into_iter().filter(|it| !is_below(it));
        let icons = above.map(|it| self.render_press(it, cx));
        let icons: Vec<_> = icons.collect();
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
