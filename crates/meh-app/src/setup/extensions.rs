use super::{
    Setup, Step,
    first_run::{group, led_by},
};
use crate::{
    mascot::Mascot,
    settings::Take,
    shell::{At, Shell},
    theme::look,
    ui::{self, Weight, heading, sign, text},
};
use gpui_kit::*;
use meh_link::api::extensions::view_model::{ExtensionRow, StatusBadge, Tone};
use meh_proto::id::ProjectId;

impl Setup {
    fn into_face(self) -> Option<Entity<Mascot>> {
        self.face.or_else(|| self.before?.into_face())
    }
}

fn is_to_add(it: &ExtensionRow) -> bool {
    let button = it.button.as_ref();
    button.is_some_and(|its| !its.does.adds().is_empty())
}

fn since_it_opened<'a>(was: &'a ExtensionRow, now: &'a [ExtensionRow]) -> &'a ExtensionRow {
    let now = now.iter().find(|it| it.id == was.id);
    now.filter(|it| !is_to_add(it)).unwrap_or(was)
}

impl Shell {
    pub fn sets_up_extensions(&self) -> bool {
        let page = self.page_of_setup().filter(|page| page.is_first_run());
        page.is_some_and(|page| matches!(page.step, Step::Project { .. } | Step::Extensions { .. }))
    }

    pub(super) fn leave_projects(
        &mut self,
        added: Option<ProjectId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let extensions = self.extensions_to_start_with();
        let face = self.setup.take().and_then(Setup::into_face);
        match added {
            Some(project) => self.go(At::New(Some(project.into())), window, cx),
            None => self.leave_settings(window, cx),
        }
        if let Some((face, step)) = face.zip(extensions) {
            let setup = Setup::new(step, "", window, cx);
            let face = Some(face);
            self.setup = Some(Setup { face, ..setup });
            self.setup_shown(window, cx);
            self.focus_main(window, cx);
        }
        cx.notify();
    }

    fn extensions_to_start_with(&self) -> Option<Step> {
        let shown = self.extensions();
        let all = &shown.here()?.to_start_with;
        let new = all.rows.iter().filter(|it| is_to_add(it));
        let (rows, text) = (new.cloned().collect::<Vec<_>>(), all.text.clone());
        (!rows.is_empty()).then_some(Step::Extensions { rows, text })
    }

    pub fn goes_on_with_enter(&self) -> bool {
        let step = self.setup.as_ref().map(|setup| &setup.step);
        matches!(step, Some(Step::Welcome | Step::Extensions { .. }))
    }

    pub(super) fn leave_extensions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.setup = None;
        self.focus_main(window, cx);
        cx.notify();
    }

    pub(super) fn render_extensions_step(
        &self,
        rows: &[ExtensionRow],
        says: &str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let shown = self.extensions();
        let now = shown.here().map_or(&[][..], |all| &all.to_start_with.rows);
        let all_are_experimental = rows.iter().all(|it| it.is_experimental);
        let title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .child(heading("What else do your agents need?"))
            .children(all_are_experimental.then(|| ui::experimental(cx)));
        let rows = rows.iter().map(|it| since_it_opened(it, now)).map(|it| {
            let is_marked = it.is_experimental && !all_are_experimental;
            self.extension_to_start_with(it, is_marked, cx)
        });
        vec![
            title.into_any_element(),
            group(rows.collect()).into_any_element(),
            text(says.to_owned(), cx).into_any_element(),
            div()
                .flex()
                .child(self.next_button("Continue", true, cx))
                .into_any_element(),
        ]
    }

    fn extension_to_start_with(
        &self,
        it: &ExtensionRow,
        is_marked: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_going = self.fields.extensions.is_going(&it.id, Take::Add);
        let control = match (&it.says, &it.button) {
            _ if is_going => Some(ui::busy("Adding", cx)),
            (Some(StatusBadge { tone, words }), _) => Some(match tone {
                Tone::Working => ui::busy(words.clone(), cx),
                _ => {
                    let tick = ui::icon("check").size(px(14.));
                    let tick = tick.text_color(look(cx).quiet).into_any_element();
                    sign(tick, words.clone())
                }
            }),
            (None, Some(button)) => {
                let button = self.drawn_button(button, &it.id, Weight::Plain, cx);
                button.map(IntoElement::into_any_element)
            }
            (None, None) => None,
        };
        let icon = ui::icon(&it.icon).text_color(look(cx).quiet);
        let key = SharedString::from(format!("offer-{}", it.id));
        let (name, about) = (it.name.clone(), it.about.clone());
        led_by(Some(icon.into_any_element()), key, name, about, cx)
            .children(is_marked.then(|| ui::experimental(cx)))
            .children(control.map(|control| {
                div()
                    .flex()
                    .flex_none()
                    .text_color(look(cx).quiet)
                    .child(control)
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_link::api::extensions::view_model::{Adds, Button, ExtensionAction};
    use serde_json::json;
    use std::prelude::v1::test;

    fn row(mark: &str, does: ExtensionAction) -> ExtensionRow {
        let (label, name) = ("Add".to_owned(), "Add Toy".to_owned());
        let asks = None;
        ExtensionRow {
            id: "own:toy".to_owned(),
            about: mark.to_owned(),
            button: Some(Button {
                label,
                name,
                does,
                asks,
                notice: None,
            }),
            ..ExtensionRow::default()
        }
    }

    #[test]
    fn a_step_keeps_the_buttons_it_opened_with_until_one_is_added() {
        let adds = |mark: &str| {
            let from = json!({"type": "offer", "extension": "own:toy", "mark": mark});
            let adds: Adds = serde_json::from_value(json!({"name": "Toy", "from": from})).unwrap();
            row(mark, ExtensionAction::Adds { each: vec![adds] })
        };
        let was = adds("1");
        assert!(is_to_add(&was));
        assert_eq!(since_it_opened(&was, &[]), &was);
        assert_eq!(since_it_opened(&was, &[adds("2")]), &was, "its text is old");
        let extension = "own:toy".parse().unwrap();
        let since = [row("Needs KVM", ExtensionAction::SetsUp { extension })];
        assert_eq!(since_it_opened(&was, &since), &since[0]);
        let mut works = was.clone();
        works.button = None;
        assert_eq!(since_it_opened(&was, std::slice::from_ref(&works)), &works);
    }
}
