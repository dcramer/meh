mod dialog;
mod marks;
mod offers;
mod page;
mod runs_on;

use marks::Marks;
pub use offers::{State, Take};
use offers::{to_add, updates};
use runs_on::said;

use crate::{
    look::look,
    names::Named as _,
    over::then,
    panel::{Listed, Permissions, Stands, Wants, in_words},
    rows::{Head, Row, section},
    shell::{At, Shell},
    ui::{self, Weight},
    update_ring,
};
use gpui_kit::*;
use meh_client::{
    agents::would_stop, devices::Shows, extensions::devices::in_the_list, known::Is,
    link::needs_a_newer_mehd, underway::has_updated, words,
};
use meh_link::api::{
    extensions::{CheckExtension, OfferedExtension, Yours},
    settings::Change,
    updates::Of,
};
use meh_proto::{
    extension::{ExtensionId, Needs, is_own},
    id::DeviceId,
    profile::Harness,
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
        let (mut agents, others): (Vec<_>, Vec<_>) = listed.partition(|it| it.agent.is_some());
        let (mut providers, others): (Vec<_>, Vec<_>) =
            others.into_iter().partition(|it| it.is_a_provider);
        providers.sort_by_key(|it| it.name.to_lowercase());
        agents.sort_by_key(|it| Harness::ALL.iter().position(|of| Some(*of) == it.agent));
        let mut rows = |those: Vec<Listed>| -> Vec<_> {
            let rows = those.into_iter();
            rows.map(|it| self.render_extension(it, &marks, cx))
                .collect()
        };
        let (agents, providers, others) = (rows(agents), rows(providers), rows(others));
        let kept = &self.hub.read(cx).index.state.extensions;
        let has_own = kept.keys().any(|id| is_own(id));
        let offered = self.hub.read(cx).offered_extensions();
        let new = offered.answer.as_deref().map(|known| to_add(known, kept));
        let new = new.unwrap_or_default().into_iter();
        let more = new.map(|offer| self.render_offered_extension(offer, &marks, cx));
        let others: Vec<_> = others.into_iter().chain(more).collect();
        let agents = (!agents.is_empty()).then(|| section("Agents", agents));
        let providers = (!providers.is_empty()).then(|| section("Providers", providers));
        let trouble = match (&offered.answer, &offered.is) {
            (Some(_), Is::Unreachable) => None,
            (_, is) => self.hub.read(cx).why_not(is),
        };
        let trouble = trouble.map(|why| ui::quiet(why, cx).into_any_element());
        let how = "Ask an agent for a panel, and keep it if you like it.";
        let how = (!has_own).then(|| ui::quiet(how, cx).into_any_element());
        let once = marks.are_in_the_title().then(|| ui::experimental(cx));
        let head = Head::new("Extensions").beside(once);
        let head = match self.update_all_extensions(cx) {
            Some(all) => head.action(all),
            None => head,
        };
        let all = [head.render()].into_iter().chain(agents).chain(providers);
        let all = all.chain([section("Panels and tools", others)]);
        all.chain(trouble).chain(how).collect()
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
        let offered = self.hub.read(cx).offered_extensions().answer;
        let listed = self.listed_extensions(cx);
        let listed = listed.iter().map(|it| (it.id.as_str(), it.is_experimental));
        Marks::new(listed, offered.as_deref())
    }

    fn render_extension(&self, it: Listed, marks: &Marks, cx: &mut Context<Self>) -> Stateful<Div> {
        let id: Option<ExtensionId> = it.id.parse().ok();
        let index = &self.hub.read(cx).index;
        let is_off = index.state.extensions_off.contains(&it.id);
        let why = self.why_it_stands_idle(&it.stands, cx);
        let says = id.filter(|_| why.is_none());
        let says = says.and_then(|id| in_the_list(index, id));
        let row = Row::new(it.name.clone())
            .in_brief()
            .a_thing()
            .dimmed(is_off);
        let row = match why {
            Some(why) => row.icon("puzzle", cx).detail(why).refused(true),
            None => row
                .lead(ui::icon(&it.icon).text_color(look(cx).quiet))
                .detail(it.about)
                .beside(self.signs_of(
                    &it.id,
                    it.brings_tools,
                    marks.marks(&it.id, it.is_experimental),
                    cx,
                )),
        };
        let row = row
            .show_some(self.update_sign(&it.id, cx))
            .show_some(says.map(|says| said(&says, format!("is-{}", it.id), &self.holes, cx)));
        let row = match id {
            Some(id) => row.opens(
                SharedString::from(format!("extension-{}", it.id)),
                cx.listener(move |shell, _, window, cx| {
                    shell.go(At::ExtensionSettings(id), window, cx);
                }),
            ),
            None => row,
        };
        let works = it.stands == Stands::Works;
        let switch = works.then(|| self.switch_of(it.id, it.name, cx));
        row.show_some(switch).render(cx)
    }

    fn switch_of(&self, id: String, name: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let on = !self.hub.read(cx).index.state.extensions_off.contains(&id);
        let key = SharedString::from(format!("turn-{id}"));
        ui::switch(key, name.clone(), on, cx).on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            shell.turn_extension(id.clone(), &name, !on, window, cx);
        }))
    }

    fn turn_extension(
        &mut self,
        extension: String,
        name: &str,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asks = format!("Turn off {name}?");
        self.change_agents(Change::TurnExtension { extension, on }, asks, window, cx);
    }

    pub fn change_agents(
        &mut self,
        change: Change,
        asks: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let stops = would_stop(&self.hub.read(cx).index, &change, meh_client::now_ms());
        if stops == 0 {
            return self.change(change, cx);
        }
        let threads = words::count(stops as u64, "working thread");
        self.confirm(
            asks,
            format!("{threads} will stop. Nothing is lost, and you can go on once it's on again."),
            "Turn off",
            then(move |shell, _, cx| shell.change(change.clone(), cx)),
            window,
            cx,
        );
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
        let brings_tools = offer.brings.tools.is_some();
        let is_marked = marks.marks(&offer.extension, offer.experimental);
        let row = Row::new(offer.name.clone())
            .in_brief()
            .a_thing()
            .lead(ui::icon(&offer.icon).text_color(look(cx).quiet))
            .detail(offer.about.clone())
            .beside(self.signs_of(&offer.extension, brings_tools, is_marked, cx));
        if self.fields.extensions.is_going(&offer.extension, Take::Add) {
            return row.show(ui::busy("Adding", cx)).render(cx);
        }
        let Some(wants) = Wants::of_an_offer(&offer) else {
            return row.detail(NEEDS_A_NEWER_MEH).render(cx);
        };
        if let Some(lacks) = self.lacks(offer.needs.as_deref().and_then(Needs::named), cx) {
            return row.show(lacks).render(cx);
        }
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
        let known = hub.offered_extensions().answer;
        let kept = &hub.index.state.extensions;
        known.map_or_else(Vec::new, |known| updates(&known, kept))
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
