mod marks;
mod offers;
mod page;

use marks::Marks;
pub use offers::State;
use offers::{Take, to_add, updates};

use crate::{
    look::look,
    names::Named as _,
    over::{Line, then},
    panel::{Listed, Permissions, Stands, Wants, in_words},
    rows::{Head, Row, group, needs_you, section},
    shell::{At, Shell},
    ui::{self, Weight},
    update_ring,
};
use gpui_kit::*;
use meh_client::{
    devices::Shows, extensions, known::Is, link::needs_a_newer_mehd, underway::has_updated,
};
use meh_link::api::{
    extensions::{CheckExtension, OfferedExtension, Yours},
    settings::Change,
    updates::Of,
};
use meh_proto::{
    extension::{Needs, is_own},
    id::DeviceId,
};

const NEEDS_A_NEWER_MEH: &str = "Update meh to use this";

impl Shell {
    fn lacks(&self, needs: Option<Needs>, cx: &App) -> Option<Div> {
        let needs = needs?;
        let mut devices = self.hub.read(cx).index.workers.values();
        let has_one = devices.any(|it| needs.fits(&it.system));
        (!has_one).then(|| ui::quiet(needs.words(), cx).flex_none())
    }

    pub fn render_extensions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let marks = self.marks_experimental_ones(cx);
        let listed = self.listed_extensions(cx).into_iter();
        let rows = listed.map(|it| self.render_extension(it, &marks, cx));
        let rows: Vec<_> = rows.collect();
        let kept = &self.hub.read(cx).index.state.extensions;
        let has_own = kept.keys().any(|id| is_own(id));
        let offered = self.hub.read(cx).offered_extensions();
        let new = offered.answer.as_deref().map(|known| to_add(known, kept));
        let new = new.unwrap_or_default().into_iter();
        let more: Vec<_> = new
            .map(|offer| self.render_offered_extension(offer, &marks, cx))
            .collect();
        let more = (!more.is_empty()).then(|| section("More from meh", more));
        let quiet = |words: String, cx: &App| {
            ui::quiet(words, cx)
                .text_size(ui::CONTROL)
                .into_any_element()
        };
        let trouble = match (&offered.answer, &offered.is) {
            (Some(_), Is::Unreachable) => None,
            (_, is) => self.hub.read(cx).why_not(is),
        };
        let trouble = trouble.map(|why| quiet(why, cx));
        let check = self.fields.extensions.trouble.clone();
        let check = check.map(|why| quiet(format!("{why}."), cx));
        let how = "Ask an agent for a panel, and keep it if you like it.".to_owned();
        let how = (!has_own).then(|| quiet(how, cx));
        let once = marks.are_in_the_title().then(|| ui::experimental(cx));
        let head = Head::new("Extensions").beside(once);
        let head = match self.update_all_extensions(cx) {
            Some(all) => head.action(all),
            None => head,
        };
        let all = [head.render(), group(rows)].into_iter();
        all.chain(more)
            .chain(trouble)
            .chain(check)
            .chain(how)
            .collect()
    }

    fn marks_experimental_ones(&self, cx: &App) -> Marks {
        let offered = self.hub.read(cx).offered_extensions().answer;
        let listed = self.listed_extensions(cx);
        let listed = listed.iter().map(|it| (it.id.as_str(), it.is_experimental));
        Marks::new(listed, offered.as_deref())
    }

    fn render_extension(&self, it: Listed, marks: &Marks, cx: &mut Context<Self>) -> Stateful<Div> {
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
                .show_some(is_own(&it.id).then(|| self.more_of_extension(it.id, it.name, cx)))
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
            .beside(self.signs_of(
                &it.id,
                it.brings_tools,
                marks.marks(&it.id, it.is_experimental),
                cx,
            ))
            .below(self.on_its_devices(&it.id, cx))
            .show_some(self.lacks(it.needs, cx))
            .show_some(on.then(|| self.wants_its_account(&it.id, cx)).flatten());
        let row = match self.settings_of(&it.id, cx) {
            Some(id) => row.opens(
                SharedString::from(format!("extension-{}", it.id)),
                cx.listener(move |shell, _, window, cx| {
                    shell.go(At::ExtensionSettings(id), window, cx);
                }),
            ),
            None => row,
        };
        let row = match is_own(&it.id) {
            true => row
                .show_some(self.extension_sign(&it.id, cx))
                .show(self.more_of_extension(it.id, it.name, cx)),
            false => row,
        };
        row.control(switch.on_click(flip)).render(cx)
    }

    fn signs_of(
        &self,
        id: &str,
        brings_tools: bool,
        is_experimental: bool,
        cx: &App,
    ) -> Option<Div> {
        let tools =
            brings_tools.then(|| self.small_sign(id, "wrench", "Tools for your agents", cx));
        let flask =
            is_experimental.then(|| self.small_sign(id, "flask-conical", "Experimental", cx));
        let has_one = tools.is_some() || flask.is_some();
        let both = div().flex().flex_none().items_center().gap(px(6.));
        has_one.then(|| both.children(tools).children(flask))
    }

    fn small_sign(&self, id: &str, icon: &str, words: &'static str, cx: &App) -> Stateful<Div> {
        let icon = ui::icon(icon).size(px(13.));
        div()
            .id(SharedString::from(format!("{words}-{id}")))
            .role(Role::Image)
            .named(words)
            .flex_none()
            .tooltip(ui::tip(words, &self.holes))
            .child(icon.text_color(look(cx).quiet))
    }

    fn on_its_devices(&self, id: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let all = extensions::on_devices(&self.hub.read(cx).index, id);
        let lines = all.into_iter().enumerate();
        let lines = lines.map(|(at, it)| {
            let key = |what: &str| SharedString::from(format!("{what}-{id}-{at}"));
            let mark = match it.is_checking {
                true => ui::spinner(key("checking"), &look(cx)),
                false => needs_you(cx).into_any_element(),
            };
            let again = (!it.to_check.is_empty()).then(|| {
                let (label, id) = (format!("Check again: {}", it.says), id.to_owned());
                let check = cx.listener(move |shell, _, _, cx| {
                    shell.check_extension(&id, &it.to_check, cx);
                });
                let icon = ui::icon("refresh-cw").text_color(look(cx).quiet);
                ui::icon_button_with(icon, key("check"), label, &self.holes, cx).on_click(check)
            });
            let mark = div()
                .flex()
                .flex_none()
                .w(px(13.))
                .justify_center()
                .child(mark);
            div()
                .flex()
                .items_center()
                .min_h(px(26.))
                .gap(px(6.))
                .child(mark)
                .child(ui::quiet(it.says, cx).min_w_0())
                .children(again)
                .into_any_element()
        });
        lines.collect()
    }

    fn check_extension(&mut self, id: &str, devices: &[DeviceId], cx: &mut Context<Self>) {
        let Some(link) = self.link(cx) else {
            return;
        };
        self.fields.extensions.trouble = None;
        for device in devices.iter().copied() {
            let extension = id.to_owned();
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
    }

    fn render_offered_extension(
        &self,
        offer: OfferedExtension,
        marks: &Marks,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let row = Row::new(offer.name.clone())
            .lead(ui::icon(&offer.icon).text_color(look(cx).quiet))
            .detail(offer.about.clone());
        let brings_tools = offer.brings.tools.is_some();
        let is_marked = marks.marks(&offer.extension, offer.experimental);
        let row = row.beside(self.signs_of(&offer.extension, brings_tools, is_marked, cx));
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
        let is_experimental = offer.experimental;
        let add = then(move |shell: &mut Self, _, cx| {
            shell.take_offers(vec![offer.clone()], Take::Add, cx);
        });
        self.confirm(title, about, "Add", add, window, cx);
        self.shows_permissions(vec![Permissions::of(wants)]);
        self.marks_as_experimental(is_experimental);
    }

    fn extension_updates(&self, cx: &App) -> Vec<OfferedExtension> {
        let hub = self.hub.read(cx);
        let known = hub.offered_extensions().answer;
        let kept = &hub.index.state.extensions;
        known.map_or_else(Vec::new, |known| updates(&known, kept))
    }

    fn extension_sign(&self, id: &str, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let ring = |shows, cx: &App| update_ring::draw(shows, 0., format!("ring-{id}"), cx);
        let of = Of::Extension {
            extension: id.to_owned(),
        };
        if has_updated(&self.hub.read(cx).index, &of) {
            let key = SharedString::from(format!("updated-{id}"));
            let ring = ring(Shows::Updated, cx);
            return Some(update_ring::still(ring, key, "Updated", &self.holes));
        }
        let updates = self.extension_updates(cx).into_iter();
        let offer = updates.into_iter().find(|offer| offer.extension == id)?;
        let key = SharedString::from(format!("update-{id}"));
        if self.fields.extensions.is_going(id) {
            let ring = ring(Shows::Restarting, cx);
            return Some(update_ring::still(ring, key, "Updating", &self.holes));
        }
        let ring = ring(Shows::Ready, cx);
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
