mod dialog;
mod marks;
mod offers;
mod page;
mod runs_on;

use marks::Marks;
pub use offers::{State, Take};
use offers::{to_add, updates};

use crate::{
    look::look,
    names::Named as _,
    over::then,
    panel::{Listed, Permissions, Stands, Wants, in_words},
    rows::{Head, Row, section},
    settings::warnings::{Tone, Warnings},
    shell::{At, Shell},
    ui::{self, Weight},
    update_ring,
};
use gpui_kit::*;
use meh_client::{
    agents::what_turning_off_stops,
    devices::Shows,
    extensions::{
        Kind,
        devices::{Mark, in_the_list},
    },
    link::needs_a_newer_mehd,
    underway::has_updated,
};
use meh_link::api::{
    extensions::{CheckExtension, OfferedExtension, Yours},
    settings::Change,
    updates::Of,
};
use meh_proto::{
    extension::{ExtensionId, is_own},
    id::DeviceId,
    profile::Harness,
};

const NEEDS_A_NEWER_MEH: &str = "Update meh to use this";

impl Shell {
    pub fn render_extensions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let marks = self.marks_experimental_ones(cx);
        let mut listed = self.listed_extensions(cx);
        listed.sort_by_key(|it| {
            let agent = Harness::IN_MEH.iter().position(|of| Some(*of) == it.agent);
            let agent = agent.unwrap_or(Harness::IN_MEH.len());
            (it.kind, agent, it.name.to_lowercase())
        });
        let offered = self.offered_extensions();
        let more = offered.here().map(|known| to_add(known, &listed));
        let more = more.unwrap_or_default().into_iter();
        let more = more.map(|offer| self.render_offered_extension(offer, &marks, cx));
        let more: Vec<_> = more.collect();
        let more = (!more.is_empty()).then(|| section("More to add", more));
        let has_own = listed.iter().any(|it| is_own(&it.id));
        let sections = Kind::ALL.into_iter().filter_map(|kind| {
            let its = listed.iter().filter(|it| it.kind == kind);
            let rows = its.map(|it| self.render_extension(it.clone(), &marks, cx));
            let rows: Vec<_> = rows.collect();
            (!rows.is_empty()).then(|| section(kind.title(), rows))
        });
        let sections: Vec<_> = sections.collect();
        let trouble = offered
            .why_not()
            .map(|why| ui::quiet(why, cx).into_any_element());
        let how = "Ask an agent for a panel, and keep it if you like it.";
        let how = (!has_own).then(|| ui::quiet(how, cx).into_any_element());
        let once = marks.are_in_the_title().then(|| ui::experimental(cx));
        let head = Head::new("Extensions").beside(once);
        let head = match self.update_all_extensions(cx) {
            Some(all) => head.action(all),
            None => head,
        };
        let all = [head.render()].into_iter().chain(sections);
        all.chain(more).chain(trouble).chain(how).collect()
    }

    fn why_it_stands_idle(&self, stands: &Stands, cx: &App) -> Option<String> {
        match stands {
            Stands::Works => None,
            Stands::NeedsANewerMeh => Some(NEEDS_A_NEWER_MEH.to_owned()),
            Stands::NeedsANewerGateway => {
                Some(needs_a_newer_mehd(&self.hub.read(cx).gateway_name()))
            }
            Stands::Broken => Some("Doesn't work with this meh".to_owned()),
        }
    }

    fn marks_experimental_ones(&self, cx: &App) -> Marks {
        let offered = self.offered_extensions();
        let listed = self.listed_extensions(cx);
        let listed = listed.iter().map(|it| (it.id.as_str(), it.is_experimental));
        Marks::new(listed, offered.here().map(|its| &**its))
    }

    fn render_extension(&self, it: Listed, marks: &Marks, cx: &mut Context<Self>) -> Stateful<Div> {
        let id: Option<ExtensionId> = it.id.parse().ok();
        let is_marked = marks.marks(&it.id, it.is_experimental);
        let row = Row::new(it.name.clone())
            .in_brief()
            .a_thing()
            .lead(ui::icon(&it.icon).text_color(look(cx).quiet))
            .detail(it.about.clone())
            .beside(is_marked.then(|| self.experimental_sign(&it.id, cx)))
            .show_some(self.update_sign(&it.id, cx))
            .show_some(self.how_it_stands(&it, id, cx));
        let row = match id {
            Some(id) => row.opens(
                SharedString::from(format!("extension-{}", it.id)),
                cx.listener(move |shell, _, window, cx| {
                    shell.go(At::ExtensionSettings(id), window, cx);
                }),
            ),
            None => row,
        };
        row.render(cx)
    }

    fn how_it_stands(
        &self,
        it: &Listed,
        id: Option<ExtensionId>,
        cx: &App,
    ) -> Option<Stateful<Div>> {
        let mut warnings = Warnings::default();
        if let Some(why) = self.why_it_stands_idle(&it.stands, cx) {
            let tone = match it.stands {
                Stands::Broken => Tone::Failed,
                _ => Tone::NeedsYou,
            };
            warnings.add(tone, why);
            return self.warning(&it.id, warnings, cx);
        }
        let says = in_the_list(&self.hub.read(cx).index, id?)?;
        let tone = match says.mark {
            Mark::Nothing => Tone::Note,
            Mark::NeedsYou => Tone::NeedsYou,
            Mark::Working => return Some(self.works_on_it(&it.id, says.words, cx)),
        };
        warnings.add(tone, says.words);
        self.warning(&it.id, warnings, cx)
    }

    fn works_on_it(&self, id: &str, words: String, cx: &App) -> Stateful<Div> {
        div()
            .id(SharedString::from(format!("works-on-{id}")))
            .role(Role::Image)
            .named(words.clone())
            .flex_none()
            .tooltip(ui::tip(words, &self.holes))
            .child(ui::spinner(&look(cx)))
    }

    pub fn change_agents(
        &mut self,
        change: Change,
        asks: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = &self.hub.read(cx).index;
        let Some(stops) = what_turning_off_stops(index, &change, meh_client::now_ms()) else {
            return self.change(change, cx);
        };
        self.confirm(
            asks,
            stops,
            "Turn off",
            then(move |shell, _, cx| shell.change(change.clone(), cx)),
            window,
            cx,
        );
    }

    fn experimental_sign(&self, id: &str, cx: &App) -> Stateful<Div> {
        const WORDS: &str = "Experimental";
        let icon = ui::icon("flask-conical").size(px(13.));
        div()
            .id(SharedString::from(format!("{WORDS}-{id}")))
            .role(Role::Image)
            .named(WORDS)
            .flex_none()
            .tooltip(ui::tip(WORDS, &self.holes))
            .child(icon.text_color(look(cx).quiet))
    }

    fn check_extension(&mut self, id: ExtensionId, device: DeviceId, cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else {
            return;
        };
        self.fields.extensions.trouble = None;
        let extension = id.to_string();
        let asked = link.ask(CheckExtension { device, extension });
        cx.spawn(async move |shell, cx| {
            let Err(error) = asked.await else {
                return;
            };
            let _ = shell.update(cx, |shell, cx| {
                let hub = shell.hub.read(cx);
                let (name, why) = (hub.device_name(device), hub.why(&error));
                let words = format!("Couldn't check {name}: {why}");
                shell.fields.extensions.trouble = Some(words);
                cx.notify();
            });
        })
        .detach();
    }

    fn render_offered_extension(
        &self,
        offer: OfferedExtension,
        marks: &Marks,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_marked = marks.marks(&offer.extension, offer.experimental);
        let row = Row::new(offer.name.clone())
            .slim()
            .a_thing()
            .lead(ui::icon(&offer.icon).text_color(look(cx).quiet))
            .detail(offer.about.clone())
            .beside(is_marked.then(|| self.experimental_sign(&offer.extension, cx)));
        if self.fields.extensions.is_going(&offer.extension, Take::Add) {
            return row.show(ui::busy("Adding", cx)).render(cx);
        }
        let Some(wants) = Wants::of_an_offer(&offer) else {
            let mut warnings = Warnings::default();
            warnings.add(Tone::NeedsYou, NEEDS_A_NEWER_MEH);
            let warning = self.warning(&offer.extension, warnings, cx);
            return row.show_some(warning).render(cx);
        };
        let id = SharedString::from(format!("add-{}", offer.extension));
        let label = format!("Add {}", offer.name);
        let add = ui::button_named(id, label, "Add", Weight::Plain, cx).on_click(cx.listener(
            move |shell, _, window, cx| {
                shell.ask_to_add(offer.clone(), wants.clone(), window, cx);
            },
        ));
        row.control(add).render(cx)
    }

    fn extension_updates(&self, cx: &App) -> Vec<OfferedExtension> {
        let hub = self.hub.read(cx);
        let known = self.offered_extensions();
        let kept = &hub.index.state.extensions;
        known
            .here()
            .map_or_else(Vec::new, |known| updates(known, kept))
    }

    fn offered_update(&self, id: &str, cx: &App) -> Option<OfferedExtension> {
        let mut updates = self.extension_updates(cx).into_iter();
        updates.find(|offer| offer.extension == id)
    }

    fn update_sign(&self, id: &str, cx: &App) -> Option<Stateful<Div>> {
        let of = Of::Extension {
            extension: id.to_owned(),
        };
        let (shows, words) = if has_updated(&self.hub.read(cx).index, &of) {
            (Shows::Updated, "Updated")
        } else if self.fields.extensions.is_going(id, Take::Update) {
            (Shows::Restarting, "Updating")
        } else {
            self.offered_update(id, cx)?;
            (Shows::Ready, "Has an update")
        };
        let ring = update_ring::draw(shows, 0., format!("ring-{id}"), cx);
        let key = SharedString::from(format!("update-{id}"));
        Some(update_ring::still(ring, key, words, &self.holes))
    }

    fn take_update_button(&self, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.fields.extensions.is_going(id, Take::Update) {
            return Some(ui::busy("Updating", cx));
        }
        let offer = self.offered_update(id, cx)?;
        let update = ui::button("update", "Update", Weight::Plain, cx);
        let update = update.on_click(cx.listener(move |shell, _, window, cx| {
            shell.update_extensions(vec![offer.clone()], window, cx);
        }));
        Some(update.into_any_element())
    }

    fn update_all_extensions(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let mut ready = self.extension_updates(cx);
        ready.retain(|offer| {
            !self
                .fields
                .extensions
                .is_going(&offer.extension, Take::Update)
        });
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
                false => asks.named(offer.name.clone()),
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
}
