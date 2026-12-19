mod offers;

pub use offers::Seen;
use offers::Take;

use crate::{
    look::look,
    over::{Line, then},
    panel::{Listed, Permissions, Stands, Wants, in_words},
    rows::{Head, Row, group, section},
    settings::Page,
    shell::{At, Shell},
    ui::{self, Weight},
    update_ring::{self, Along},
};
use gpui_kit::*;
use meh_client::{devices::Shows, link::needs_a_newer_mehd};
use meh_link::{
    api::{
        extensions::{OfferedExtension, Yours},
        settings::Change,
    },
    place::tags,
};
use meh_proto::extension::{Needs, is_own};

const NEEDS_A_NEWER_MEH: &str = "Update meh to use this";

impl Shell {
    pub fn shows_extensions(&self) -> bool {
        self.at == At::Settings(Page::Extensions)
    }

    fn lacks(&self, needs: Option<Needs>, cx: &App) -> Option<Div> {
        let needs = needs?;
        let index = &self.hub.read(cx).index;
        let mut devices = index.state.devices.keys();
        let has_one = devices.any(|id| tags(index, *id).contains(needs.tag()));
        (!has_one).then(|| ui::quiet(needs.words(), cx).flex_none())
    }

    pub fn render_extensions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let listed = self.listed_extensions(cx).into_iter();
        let rows = listed.map(|it| self.render_extension(it, cx));
        let rows: Vec<_> = rows.collect();
        let kept = &self.hub.read(cx).index.state.extensions;
        let has_own = !kept.is_empty();
        let new = self.fields.extensions.to_add(kept).into_iter();
        let more: Vec<_> = new
            .map(|offer| self.render_offered_extension(offer, cx))
            .collect();
        let more = (!more.is_empty()).then(|| section("More from meh", more));
        let quiet =
            |words: String, cx: &App| ui::quiet(words, cx).text_size(px(13.)).into_any_element();
        let trouble = self.fields.extensions.trouble.clone();
        let trouble = trouble.map(|why| quiet(format!("{why}."), cx));
        let how = "Ask an agent for a panel, and keep it if you like it.".to_owned();
        let how = (!has_own).then(|| quiet(how, cx));
        let head = Head::new("Extensions");
        let head = match self.update_all_extensions(cx) {
            Some(all) => head.action(all),
            None => head,
        };
        let all = [head.render(), group(rows)].into_iter();
        all.chain(more).chain(trouble).chain(how).collect()
    }

    fn render_extension(&self, it: Listed, cx: &mut Context<Self>) -> Stateful<Div> {
        let row = Row::new(it.name.clone());
        if it.stands != Stands::Works {
            let why = match it.stands {
                Stands::NeedsANewerMeh => NEEDS_A_NEWER_MEH.to_owned(),
                Stands::NeedsANewerGateway => needs_a_newer_mehd(&self.hub.read(cx).gateway_name()),
                Stands::Broken | Stands::Works => "Doesn't work with this meh".to_owned(),
            };
            return row
                .icon("puzzle", cx)
                .detail(why)
                .refused(true)
                .show_some(self.extension_sign(&it.id, cx))
                .show(self.more_of_extension(it.id, it.name, cx))
                .render(cx);
        }
        let on = !self
            .hub
            .read(cx)
            .index
            .state
            .extensions_off
            .contains(&it.id);
        let id = it.id.clone();
        let flip = cx.listener(move |shell, _, _, cx| {
            let extension = id.clone();
            shell.change(Change::TurnExtension { extension, on: !on }, cx);
        });
        let switch = ui::switch(SharedString::from(&it.id), it.name.clone(), on, cx);
        let row = row
            .lead(ui::icon(&it.icon).text_color(look(cx).quiet))
            .detail(it.about)
            .show_some(self.lacks(it.needs, cx));
        let row = match is_own(&it.id) {
            true => row
                .show_some(self.extension_sign(&it.id, cx))
                .show(self.more_of_extension(it.id, it.name, cx)),
            false => row,
        };
        row.control(switch.on_click(flip)).render(cx)
    }

    fn render_offered_extension(
        &self,
        offer: OfferedExtension,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let row = Row::new(offer.name.clone())
            .lead(ui::icon(&offer.icon).text_color(look(cx).quiet))
            .detail(offer.about.clone());
        if self.fields.extensions.is_going(&offer.extension) {
            return row.show(ui::busy("Adding", cx)).render(cx);
        }
        let Some(wants) = Wants::of_an_offer(&offer) else {
            return row.detail(NEEDS_A_NEWER_MEH).render(cx);
        };
        if let Some(lacks) = self.lacks(offer.needs.as_deref().and_then(Needs::named), cx) {
            return row.show(lacks).render(cx);
        }
        let id = SharedString::from(format!("add-{}", offer.extension));
        let add = ui::button(id, "Add", Weight::Plain, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                shell.ask_to_add(offer.clone(), wants.clone(), window, cx);
            },
        ));
        row.control(add).render(cx)
    }

    fn ask_to_add(
        &mut self,
        offer: OfferedExtension,
        wants: Wants,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = format!("Add {}?", offer.name);
        let about = format!("{}.", offer.about);
        let add = then(move |shell: &mut Self, _, cx| {
            shell.take_offers(vec![offer.clone()], Take::Add, cx);
        });
        self.confirm(title, about, "Add", add, window, cx);
        self.shows_permissions(vec![Permissions::of(wants)]);
    }

    fn extension_updates(&self, cx: &App) -> Vec<OfferedExtension> {
        let kept = &self.hub.read(cx).index.state.extensions;
        self.fields.extensions.updates(kept)
    }

    fn extension_sign(&self, id: &str, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let ring =
            |shows, along, cx: &App| update_ring::draw(shows, along, format!("ring-{id}"), cx);
        if let Some(at) = self.hub.read(cx).updates.extension_updated_at(id) {
            let along = Along {
                passed_at: Some(at),
                ..Along::default()
            };
            let key = SharedString::from(format!("updated-{id}"));
            let ring = ring(Shows::Updated, along, cx);
            return Some(update_ring::still(ring, key, "Updated", &self.holes));
        }
        let updates = self.extension_updates(cx).into_iter();
        let offer = updates.into_iter().find(|offer| offer.extension == id)?;
        let key = SharedString::from(format!("update-{id}"));
        if self.fields.extensions.is_going(id) {
            let ring = ring(Shows::Restarting, Along::default(), cx);
            return Some(update_ring::still(ring, key, "Updating", &self.holes));
        }
        let ring = ring(Shows::Ready, Along::default(), cx);
        let words = format!("Update {}", offer.name);
        let update = cx.listener(move |shell, _, window, cx| {
            shell.update_extensions(vec![offer.clone()], window, cx);
        });
        Some(ui::icon_button_with(ring, key, words, &self.holes, cx).on_click(update))
    }

    fn update_all_extensions(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let mut ready = self.extension_updates(cx);
        ready.retain(|offer| !self.fields.extensions.is_going(&offer.extension));
        (ready.len() > 1).then(|| {
            ui::button("update-all", "Update all", Weight::Plain, cx).on_click(cx.listener(
                move |shell, _, window, cx| shell.update_extensions(ready.clone(), window, cx),
            ))
        })
    }

    fn update_extensions(
        &mut self,
        all: Vec<OfferedExtension>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wants_more =
            |offer: &OfferedExtension| !matches!(offer.yours, Yours::Older { wants_more: false });
        let (ask, go): (Vec<_>, Vec<_>) = all.into_iter().partition(wants_more);
        if !go.is_empty() {
            self.take_offers(go, Take::Update, cx);
        }
        if ask.is_empty() {
            return;
        }
        let is_one = ask.len() == 1;
        let permissions = ask.iter().filter_map(|offer| {
            let wants = Wants::of_an_offer(offer)?;
            let asks = match self.extension(&offer.extension, cx) {
                Some(had) => Permissions::since(wants, &*had),
                None => Permissions::of(wants),
            };
            Some(match is_one {
                true => asks,
                false => asks.titled(offer.name.clone()),
            })
        });
        let permissions = permissions.collect();
        let text = match is_one {
            true => "What it asks for has changed.",
            false => "What they ask for has changed.",
        };
        let names: Vec<_> = ask.iter().map(|offer| offer.name.clone()).collect();
        let update = then(move |shell: &mut Self, _, cx| {
            shell.take_offers(ask.clone(), Take::Update, cx);
        });
        let title = format!("Update {}?", in_words(&names));
        self.confirm(title, text, "Update", update, window, cx);
        self.shows_permissions(permissions);
    }

    fn more_of_extension(
        &self,
        id: String,
        name: String,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let key = SharedString::from(format!("more-{id}"));
        ui::more(key.clone(), &self.spots, &self.holes, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                let at = shell.spots.menu(key.clone());
                shell.show_extension_menu(id.clone(), name.clone(), at, window, cx);
            },
        ))
    }

    fn show_extension_menu(
        &mut self,
        id: String,
        name: String,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let it = self.extension(&id, cx);
        let permissions = it.map(|it| {
            Line::new("Permissions…", move |shell, window, cx| {
                shell.show_permissions(&it, window, cx);
            })
        });
        let remove = Line::new("Remove…", move |shell, window, cx| {
            let id = id.clone();
            shell.confirm_removal(
                format!("Remove {name}?"),
                "It goes from every thread, on all your computers, and so do its notes.",
                vec![],
                "Remove extension",
                then(move |shell, _, cx| {
                    let extension = id.clone();
                    shell.change(Change::RemoveExtension { extension }, cx);
                }),
                window,
                cx,
            );
        });
        let remove = Line {
            danger: true,
            ..remove
        };
        let lines = permissions.into_iter().chain([remove]).collect();
        self.show_menu(at, lines, window, cx);
    }
}
