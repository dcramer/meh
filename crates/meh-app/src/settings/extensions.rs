use crate::{
    look::look,
    over::{Line, then},
    panel::what_it_may,
    rows::{Head, Row, group},
    shell::Shell,
    ui,
};
use gpui_kit::*;
use meh_link::shared::Op;
use meh_proto::extension::is_own;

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
        let has_own = !self.hub.read(cx).index.state.extensions.is_empty();
        let how = (!has_own).then(|| {
            ui::quiet("Ask an agent for a panel, and keep it if you like it.", cx)
                .text_size(px(13.))
                .into_any_element()
        });
        let head = Head::new("Extensions").render();
        [head, group(rows)].into_iter().chain(how).collect()
    }

    fn show_extension_menu(
        &mut self,
        id: String,
        name: String,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        self.show_menu(at, vec![remove], window, cx);
    }
}
