use crate::{
    shell::{At, Shell},
    theme::{button_ground, button_pointed_at, look},
    ui::{self, Outlined as _},
};
use gpui_kit::*;
use meh_client::{column::Column, compose::folded::FoldedLine, tabs::Pane};
use std::path::PathBuf;

const HEIGHT: f32 = 40.;
const MARK_COLUMN: f32 = 20.;
const GAP: f32 = 10.;

impl Shell {
    pub(super) fn can_fold_composer(&self, pane: Pane, window: &Window) -> bool {
        pane == Pane::Main
            && matches!(self.at, At::Thread(_))
            && self.is_conversation_covered(window)
    }

    pub(crate) fn is_composer_folded(&self, pane: Pane, window: &Window) -> bool {
        self.kept.composer_folded
            && self.can_fold_composer(pane, window)
            && self.talks_here(pane).is_none()
    }

    pub(crate) fn fold_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.talks_here(Pane::Main).is_some() {
            self.stop_talking(cx);
        }
        self.keep(cx, |kept| kept.composer_folded = true);
        self.composes_in(Pane::Main);
        self.focus_main(window, cx);
    }

    pub(super) fn unfold_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.let_go_of_page(cx);
        self.composes_in(Pane::Main);
        self.focus_composer(Pane::Main, window, cx);
    }

    pub(crate) fn focus_composer(
        &mut self,
        pane: Pane,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_composer_folded(pane, window) {
            self.keep(cx, |kept| kept.composer_folded = false);
        }
        self.composer_in(pane).focus(window, cx);
    }

    pub(super) fn render_folded_composer(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let thread = self.at.thread()?;
        let typed = self.composer.value(cx);
        let files = self.attached(Pane::Main, cx).len();
        let prompt = self.placeholder(Pane::Main, cx);
        let line = FoldedLine::of(&self.hub.read(cx).index, thread, &typed, files, prompt)?;
        let look = look(cx);
        let is_drop_lit = self.is_composer_drop_lit(Pane::Main, window, cx);
        let (mark, tone) = match &line {
            FoldedLine::Asks(_) => {
                let column = div().flex().flex_none().w(px(MARK_COLUMN)).justify_center();
                (Some(column.child(ui::rows::needs_you(cx))), look.text)
            }
            FoldedLine::Draft(_) => (None, look.text),
            FoldedLine::Prompt(_) => (None, look.quiet),
        };
        let lit = look.pop.blend(button_pointed_at(&look));
        let bounds_cell = self.composer.bounds.clone();
        let head = div().id("folded-composer");
        let row = ui::fold_head(head, "Show the message box", false, &look)
            .relative()
            .flex()
            .items_center()
            .gap(px(GAP))
            .w_full()
            .max_w(px(Column::READING))
            .h(px(HEIGHT))
            .px(px(Column::BOX_INSET - ui::OUTLINE))
            .rounded(ui::corner::FRAME)
            .outlined(&look)
            .bg(if is_drop_lit { lit } else { look.pop })
            .hover(|row| row.bg(look.pop.blend(button_ground(&look))))
            .children(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(ui::text::BODY)
                    .text_color(tone)
                    .child(line.words().to_owned()),
            )
            .child(ui::icon("chevron-up").text_color(look.quiet))
            .child(self.holes.record())
            .child(
                canvas(
                    move |bounds, _, _| bounds_cell.set(Some(bounds)),
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .on_click(cx.listener(|shell, _, window, cx| shell.unfold_composer(window, cx)))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.bg(lit))
            .on_drop(cx.listener(|shell, paths: &ExternalPaths, window, cx| {
                let paths: Vec<PathBuf> = paths.paths().to_vec();
                shell.attach_files(Pane::Main, paths, cx);
                shell.unfold_composer(window, cx);
            }));
        Some(
            div()
                .flex()
                .justify_center()
                .w_full()
                .px(px(self.column(Pane::Main).margin))
                .pt(px(8.))
                .pb(px(self.column_to_level_with(Pane::Main).bottom_gap()))
                .child(row)
                .into_any_element(),
        )
    }
}
