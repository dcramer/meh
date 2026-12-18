use crate::{
    look::look,
    over::{Line, then},
    panel::what_it_may,
    rows::{Head, Row, group, section},
    shell::Shell,
    ui::{self, Weight},
};
use gpui_kit::*;
use meh_extensions::{Offer, offered};
use meh_link::shared::{Op, Package};
use meh_proto::extension::is_own;

fn package(offer: &Offer) -> Package {
    Package {
        manifest: offer.manifest.into(),
        code: offer.code.into(),
    }
}

impl Shell {
    pub fn render_extensions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let rows = self.all_extensions(cx).into_iter().map(|it| {
            let state = &self.hub.read(cx).index.state;
            let on = !state.extensions_off.contains(&it.id);
            let name = it.is.panel.name.clone();
            let id = it.id.clone();
            let flip = cx.listener(move |shell, _, _, cx| {
                let id = id.clone();
                shell.change(Op::Extension { id, on: !on }, cx);
            });
            let switch = ui::switch(SharedString::from(&it.id), name.clone(), on, cx);
            let row =
                Row::new(name.clone()).lead(ui::icon(&it.is.panel.icon).text_color(look(cx).quiet));
            let row = if is_own(&it.id) {
                let (id, key) = (it.id.clone(), SharedString::from(format!("more-{}", it.id)));
                let more = ui::more(key.clone(), &self.spots, &self.holes, cx).on_click(
                    cx.listener(move |shell, _, window, cx| {
                        let at = shell.spots.menu(key.clone());
                        shell.show_extension_menu(id.clone(), name.clone(), at, window, cx);
                    }),
                );
                let about = it.about.trim_end_matches('.');
                row.detail(format!("{about}. {}", what_it_may(&it.is.may)))
                    .show(more)
            } else {
                row.detail(it.about.clone())
            };
            row.control(switch.on_click(flip)).render(cx)
        });
        let rows: Vec<_> = rows.collect();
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
                        shell.ask_to_add(offer, "Add", window, cx);
                    },
                ));
                Row::new(offer.it.is.panel.name.clone())
                    .lead(ui::icon(&offer.it.is.panel.icon).text_color(look(cx).quiet))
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
        let head = Head::new("Extensions").render();
        let all = [head, group(rows)].into_iter();
        all.chain(more).chain(how).collect()
    }

    fn ask_to_add(
        &mut self,
        offer: &'static Offer,
        verb: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = &offer.it.is.panel.name;
        let may = what_it_may(&offer.it.is.may);
        let add = then(move |shell: &mut Self, _, cx| {
            shell.keep_extension(offer.it.id.clone(), package(offer), cx);
        });
        self.confirm(
            format!("{verb} {name}?"),
            format!("It'll be in every thread, on all your computers. {may}"),
            verb,
            add,
            window,
            cx,
        );
    }

    fn show_extension_menu(
        &mut self,
        id: String,
        name: String,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let update = id.clone();
        let remove = Line::new("Remove…", move |shell, window, cx| {
            let id = id.clone();
            shell.confirm_removal(
                format!("Remove {name}?"),
                "It goes from every thread, on all your computers.",
                vec![],
                "Remove extension",
                then(move |shell, _, cx| {
                    let (id, package) = (id.clone(), None);
                    shell.change(Op::ExtensionKept { id, package }, cx);
                }),
                window,
                cx,
            );
        });
        let remove = Line {
            danger: true,
            ..remove
        };
        let kept = &self.hub.read(cx).index.state.extensions;
        let newer = offered().iter().find(|offer| {
            offer.it.id == update && kept.get(&update).is_some_and(|it| *it != package(offer))
        });
        let newer = newer.map(|offer| {
            Line::new("Update…", move |shell, window, cx| {
                shell.ask_to_add(offer, "Update", window, cx);
            })
        });
        self.show_menu(at, newer.into_iter().chain([remove]).collect(), window, cx);
    }
}
