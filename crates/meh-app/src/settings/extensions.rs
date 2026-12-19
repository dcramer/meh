use crate::{
    look::look,
    over::{Line, then},
    panel::{Permissions, names},
    rows::{Head, Row, group, section},
    shell::Shell,
    ui::{self, Weight},
    update_ring::{self, Along},
};
use gpui_kit::*;
use meh_client::{
    devices::Shows,
    extensions::{Newer, from_this_app},
};
use meh_extensions::{Offer, offered};
use meh_link::api::settings::Change;
use meh_proto::extension::is_own;

impl Shell {
    pub fn render_extensions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows = self.all_extensions(cx).into_iter().map(|it| {
            let state = &self.hub.read(cx).index.state;
            let on = !state.extensions_off.contains(&it.id);
            let name = it.is.shown_as().name.clone();
            let id = it.id.clone();
            let flip = cx.listener(move |shell, _, _, cx| {
                let extension = id.clone();
                shell.change(Change::TurnExtension { extension, on: !on }, cx);
            });
            let switch = ui::switch(SharedString::from(&it.id), name.clone(), on, cx);
            let row = Row::new(name.clone())
                .lead(ui::icon(&it.is.shown_as().icon).text_color(look(cx).quiet));
            let row = if is_own(&it.id) {
                row.detail(it.about.clone())
                    .show_some(self.extension_sign(&it.id, cx))
                    .show(self.more_of_extension(it.id.clone(), name, cx))
            } else {
                row.detail(it.about.clone())
            };
            row.control(switch.on_click(flip)).render(cx)
        });
        let mut rows: Vec<_> = rows.collect();
        rows.extend(self.unloadable_extensions(cx).into_iter().map(|it| {
            Row::new(it.name.clone())
                .icon("puzzle", cx)
                .detail("Doesn't work with this meh")
                .refused(true)
                .show_some(self.extension_sign(&it.id, cx))
                .show(self.more_of_extension(it.id, it.name, cx))
                .render(cx)
        }));
        let kept = &self.hub.read(cx).index.state.extensions;
        let has_own = !kept.is_empty();
        let more = offered()
            .iter()
            .filter(|offer| !kept.contains_key(&offer.it.id));
        let more: Vec<_> = more
            .map(|offer| {
                let id = SharedString::from(format!("add-{}", offer.it.id));
                let add = ui::button(id, "Add", Weight::Plain, cx).on_click(cx.listener(
                    |shell, _, window, cx| {
                        shell.ask_to_add(offer, window, cx);
                    },
                ));
                Row::new(offer.it.is.shown_as().name.clone())
                    .lead(ui::icon(&offer.it.is.shown_as().icon).text_color(look(cx).quiet))
                    .detail(offer.it.about.clone())
                    .control(add)
                    .render(cx)
            })
            .collect();
        let more = (!more.is_empty()).then(|| section("More from meh", more));
        let how = (!has_own).then(|| {
            ui::quiet("Ask an agent for a panel, and keep it if you like it.", cx)
                .text_size(px(13.))
                .into_any_element()
        });
        let head = Head::new("Extensions");
        let head = match self.update_all_extensions(cx) {
            Some(all) => head.action(all),
            None => head,
        };
        let all = [head.render(), group(rows)].into_iter();
        all.chain(more).chain(how).collect()
    }

    fn ask_to_add(&mut self, offer: &'static Offer, window: &mut Window, cx: &mut Context<Self>) {
        let name = &offer.it.is.shown_as().name;
        let add = then(move |shell: &mut Self, _, cx| {
            let package = from_this_app(&offer.package);
            shell.keep_extension(offer.it.id.clone(), package, cx);
        });
        let about = format!("{}.", offer.it.about);
        self.confirm(format!("Add {name}?"), about, "Add", add, window, cx);
        self.shows_permissions(vec![Permissions::of(&offer.it)]);
    }

    fn extension_sign(&self, id: &str, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let hub = self.hub.read(cx);
        let offer = offered().iter().find(|offer| offer.it.id == id)?;
        let ring =
            |shows, along, cx: &App| update_ring::draw(shows, along, format!("ring-{id}"), cx);
        if let Some(at) = hub.updates.extension_updated_at(id) {
            let along = Along {
                passed_at: Some(at),
                ..Along::default()
            };
            let key = SharedString::from(format!("updated-{id}"));
            let ring = ring(Shows::Updated, along, cx);
            return Some(update_ring::still(ring, key, "Updated", &self.holes));
        }
        hub.newer_extension(offer)?;
        let ring = ring(Shows::Ready, Along::default(), cx);
        let key = SharedString::from(format!("update-{id}"));
        let words = format!("Update {}", offer.it.is.shown_as().name);
        let update = cx.listener(move |shell, _, window, cx| {
            shell.update_extensions(vec![offer], window, cx);
        });
        Some(ui::icon_button_with(ring, key, words, &self.holes, cx).on_click(update))
    }

    fn update_all_extensions(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let hub = self.hub.read(cx);
        let all = offered().iter();
        let ready: Vec<_> = all
            .filter(|offer| hub.newer_extension(offer).is_some())
            .collect();
        (ready.len() > 1).then(|| {
            ui::button("update-all", "Update all", Weight::Plain, cx).on_click(cx.listener(
                move |shell, _, window, cx| shell.update_extensions(ready.clone(), window, cx),
            ))
        })
    }

    fn update_extensions(
        &mut self,
        all: Vec<&'static Offer>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.read(cx);
        let wants_more = |offer: &&Offer| hub.newer_extension(offer) == Some(Newer::WantsMore);
        let (ask, go): (Vec<_>, Vec<_>) = all.into_iter().partition(wants_more);
        self.hub.update(cx, |hub, cx| {
            go.into_iter()
                .for_each(|offer| hub.update_extension(offer, cx));
        });
        if ask.is_empty() {
            return;
        }
        let is_one = ask.len() == 1;
        let permissions = ask.iter().map(|offer| {
            let asks = match self.extension(&offer.it.id, cx) {
                Some(had) => Permissions::since(&offer.it, &had),
                None => Permissions::of(&offer.it),
            };
            match is_one {
                true => asks,
                false => asks.titled(offer.it.is.shown_as().name.clone()),
            }
        });
        let permissions = permissions.collect();
        let text = match is_one {
            true => "What it asks for has changed.",
            false => "What they ask for has changed.",
        };
        let title = names(&ask.iter().map(|offer| &offer.it).collect::<Vec<_>>());
        let update = then(move |shell: &mut Self, _, cx| {
            shell.hub.update(cx, |hub, cx| {
                ask.iter().for_each(|offer| hub.update_extension(offer, cx));
            });
        });
        self.confirm(
            format!("Update {title}?"),
            text,
            "Update",
            update,
            window,
            cx,
        );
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
