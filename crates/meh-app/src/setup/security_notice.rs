use crate::{
    setup::{Pick, Step, Whose, first_run::own_name},
    shell::Shell,
    ui::{self, Weight, heading, text},
};
use gpui_kit::*;

#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    On(Pick),
    Server,
}

impl Place {
    fn facts(&self) -> [(&'static str, String); 3] {
        let (there, too) = match self {
            Self::On(_) => (format!("on this {}", own_name()), "here"),
            Self::Server => ("on the server".to_owned(), "there"),
        };
        [
            (
                "Agents run without asking",
                format!("They have the same access as your user account {there}."),
            ),
            (
                "Connected apps can start agents",
                format!("For example, meh on your phone can run commands {too}."),
            ),
            (
                "Keep those devices locked",
                "If you lose one, remove it in Settings.".to_owned(),
            ),
        ]
    }

    fn next(&self) -> String {
        match self {
            Self::On(_) => format!("Set up this {}", own_name()),
            Self::Server => "Set up a server".to_owned(),
        }
    }
}

impl Shell {
    pub fn set_up_first(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        let Some(setup) = self.setup.as_mut().filter(|setup| !setup.waiting) else {
            return;
        };
        let has_meh = matches!(&place, Place::On(pick) if setup.standing_of(pick).is_some());
        if has_meh || !setup.is_someones_first() {
            return self.set_up_at(place, window, cx);
        }
        (setup.trouble, setup.picked) = (None, None);
        setup.step = Step::LikeSsh(place);
        cx.notify();
    }

    pub fn set_up_at(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        match place {
            Place::On(pick) => {
                if let Some(setup) = &mut self.setup {
                    setup.step = Step::Choose;
                }
                self.run_agents_on(pick, cx);
            }
            Place::Server => self.reach_another(Whose::New, window, cx),
        }
    }

    pub fn render_like_ssh(&self, place: &Place, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let facts = place.facts().map(|(title, words)| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(text(words, cx))
        });
        let back = ui::button("back-to-start", "Back", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, _, cx| shell.back_to_the_start(cx)));
        vec![
            heading("Treat meh like SSH").into_any_element(),
            div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .children(facts)
                .into_any_element(),
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(self.next_button(place.next(), true, cx))
                .child(back)
                .into_any_element(),
        ]
    }
}
