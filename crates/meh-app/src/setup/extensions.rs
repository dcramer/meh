use super::{
    Setup, Step,
    first_run::{group, led_by},
};
use crate::{
    face::Face,
    look::look,
    panel::Wants,
    settings::Take,
    shell::{At, Shell},
    ui::{self, Weight, heading, sign, text},
};
use gpui_kit::*;
use meh_client::{
    extensions::{
        devices::{SinceAdded, since_added},
        to_recommend,
    },
    words,
};
use meh_link::api::extensions::OfferedExtension;
use meh_proto::id::ProjectId;

fn what_they_may(offers: &[OfferedExtension]) -> String {
    let runs = match offers {
        [_] => "It runs a program on your devices.",
        _ => "Each runs a program on your devices.",
    };
    let on_the_device = offers.iter().filter(|offer| {
        let ours = offer.ours();
        ours.is_ok_and(|ours| ours.server.runs_on.is_some())
    });
    let on_the_device: Vec<_> = on_the_device.map(|offer| offer.name.clone()).collect();
    match on_the_device.is_empty() {
        true => runs.to_owned(),
        false => {
            let names = words::all(&on_the_device);
            format!("{runs} Apps in {names} aren't sandboxed.")
        }
    }
}

impl Setup {
    fn into_face(self) -> Option<Entity<Face>> {
        self.face.or_else(|| self.before?.into_face())
    }
}

impl Shell {
    pub fn is_at_projects_first(&self) -> bool {
        let page = self.page_of_setup().filter(|page| page.is_first_run());
        page.is_some_and(|page| matches!(page.step, Step::Project { .. }))
    }

    pub(super) fn leave_projects(
        &mut self,
        added: Option<ProjectId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offers = self.offers_to_start_with(cx);
        let face = self.setup.take().and_then(Setup::into_face);
        match added {
            Some(project) => self.go(At::New(Some(project)), window, cx),
            None => self.leave_settings(window, cx),
        }
        if let Some(face) = face
            && !offers.is_empty()
        {
            let step = Step::Extensions { offers };
            let setup = Setup::new(step, "", window, cx);
            let face = Some(face);
            self.setup = Some(Setup { face, ..setup });
            self.setup_shown(window, cx);
            self.focus_main(window, cx);
        }
        cx.notify();
    }

    fn offers_to_start_with(&self, cx: &App) -> Vec<OfferedExtension> {
        let hub = self.hub.read(cx);
        let offered = self.offered_extensions();
        let Some(known) = offered.here() else {
            return vec![];
        };
        let mut offers = to_recommend(&hub.index, known);
        offers.retain(|offer| {
            let wants = Wants::of_an_offer(offer);
            wants.is_some_and(|wants| wants.is_only_a_program())
        });
        offers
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
        offers: &[OfferedExtension],
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let all_are_experimental = offers.iter().all(|offer| offer.experimental);
        let title = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .child(heading("What else do your agents need?"))
            .children(all_are_experimental.then(|| ui::experimental(cx)));
        let rows = offers.iter().map(|offer| {
            let is_marked = offer.experimental && !all_are_experimental;
            self.extension_to_start_with(offer, is_marked, cx)
        });
        vec![
            title.into_any_element(),
            group(rows.collect()).into_any_element(),
            text(what_they_may(offers), cx).into_any_element(),
            div()
                .flex()
                .child(self.next_button("Continue", true, cx))
                .into_any_element(),
        ]
    }

    fn extension_to_start_with(
        &self,
        offer: &OfferedExtension,
        is_marked: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let index = &self.hub.read(cx).index;
        let is_there = index.state.extensions.contains_key(&offer.extension);
        let id = offer.extension.parse().ok().filter(|_| is_there);
        let since = id.map(|id| (id, since_added(index, id)));
        let name = offer.name.clone();
        let about = match &since {
            Some((_, SinceAdded::NeedsYou(words))) => words.clone(),
            _ => offer.about.clone(),
        };
        let key = |what: &str| SharedString::from(format!("{what}-{}", offer.extension));
        let control = match since {
            Some((_, SinceAdded::Checking)) => ui::busy("Checking", cx),
            Some((_, SinceAdded::Works)) => {
                let tick = ui::icon("check").size(px(14.));
                sign(tick.text_color(look(cx).quiet).into_any_element(), "Added")
            }
            Some((id, SinceAdded::NeedsYou(_))) => {
                let label = format!("Set up {name}");
                ui::button_named(key("set-up"), label, "Set up", Weight::Plain, cx)
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.set_up_extension(id, window, cx);
                    }))
                    .into_any_element()
            }
            None if self.fields.extensions.is_going(&offer.extension, Take::Add) => {
                ui::busy("Adding", cx)
            }
            None => {
                let label = format!("Add {name}");
                let offer = offer.clone();
                ui::button_named(key("add"), label, "Add", Weight::Plain, cx)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.take_offers(vec![offer.clone()], Take::Add, cx);
                    }))
                    .into_any_element()
            }
        };
        let icon = ui::icon(&offer.icon).text_color(look(cx).quiet);
        led_by(Some(icon.into_any_element()), key("offer"), name, about, cx)
            .children(is_marked.then(|| ui::experimental(cx)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .text_color(look(cx).quiet)
                    .child(control),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::prelude::v1::test;

    #[test]
    fn it_names_what_isnt_sandboxed() {
        let offer = |name: &str, runs_on: Option<&str>| OfferedExtension {
            name: name.to_owned(),
            ours: json!({"api": 11, "server": {"runs_on": runs_on}}),
            ..OfferedExtension::default()
        };
        let (browser, phone) = (offer("Browser", None), offer("Phone", Some("host")));
        assert_eq!(
            what_they_may(std::slice::from_ref(&browser)),
            "It runs a program on your devices."
        );
        assert_eq!(
            what_they_may(&[browser, phone.clone(), offer("Tablet", Some("host"))]),
            "Each runs a program on your devices. Apps in Phone and Tablet aren't sandboxed."
        );
        assert_eq!(
            what_they_may(&[phone]),
            "It runs a program on your devices. Apps in Phone aren't sandboxed."
        );
    }
}
