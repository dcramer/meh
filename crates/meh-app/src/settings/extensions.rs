use crate::{
    look::look,
    rows::{Head, Row, group},
    shell::Shell,
    ui,
};
use gpui_kit::*;
use meh_extensions::ours;
use meh_link::shared::Op;

impl Shell {
    pub fn render_extensions(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let off = &self.hub.read(cx).index.state.extensions_off;
        let all = ours().iter().map(|it| (it, !off.contains(&it.id)));
        let all: Vec<_> = all.collect();
        let rows = all.into_iter().map(|(it, on)| {
            let name = it.is.panel.name.clone();
            let id = it.id.clone();
            let flip = cx.listener(move |shell, _, _, cx| {
                let id = id.clone();
                shell.change(Op::Extension { id, on: !on }, cx);
            });
            let switch = ui::switch(SharedString::from(&it.id), name.clone(), on, cx);
            Row::new(name)
                .lead(ui::icon(&it.is.panel.icon).text_color(look(cx).quiet))
                .detail(it.about.clone())
                .control(switch.on_click(flip))
                .render(cx)
        });
        let rows: Vec<_> = rows.collect();
        vec![Head::new("Extensions").render(), group(rows)]
    }
}
