use super::{BETWEEN, line};
use crate::{
    Confirm,
    look::look,
    over::{Kind, Line},
    shell::{At, Shell},
    ui::{self, Ring as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    extensions::{InSidebar, Listed},
    project_name,
    sidebar::Place,
};
use meh_link::api::extensions::PinPage;
use meh_proto::extension::ExtensionId;

const UNPIN: Pixels = px(22.);

impl Shell {
    fn in_sidebar(&self, cx: &App) -> InSidebar {
        let hub = self.hub.read(cx);
        InSidebar::new(&hub.index, &self.pages(cx), hub.prefs.last_project)
    }

    fn is_at_page(&self, its: &Listed) -> bool {
        let is_it = match (self.at, its.place) {
            (At::Extension(_, id), Place::Extension(_, its)) => id == its,
            (At::PageOfAccount(id), Place::PageOfAccount(its)) => id == its,
            _ => false,
        };
        is_it && !self.shows_trouble
    }

    pub fn pin_page(&mut self, extension: ExtensionId, pinned: bool, cx: &mut Context<Self>) {
        self.change(PinPage { extension, pinned }, cx);
    }

    pub(super) fn render_pages_of_extensions(&self, cx: &mut Context<Self>) -> Option<Div> {
        let all = self.in_sidebar(cx);
        all.all().next()?;
        let is_elsewhere = all.all().any(|its| !its.is_pinned && self.is_at_page(its));
        let more = all.has_more().then(|| {
            let count = all.all().count().to_string();
            line("pages", "layout-grid", "Pages", &count, is_elsewhere, cx)
                .relative()
                .child(self.spots.record("pages".into()))
                .on_click(cx.listener(|shell, _, window, cx| {
                    let at = shell.spots.menu_from_the_left("pages");
                    shell.show_list(Kind::Pages(at), window, cx);
                }))
        });
        let pinned: Vec<_> = all
            .pinned()
            .map(|its| self.render_pinned_page(its, cx))
            .collect();
        let lines = div().flex().flex_col().gap(BETWEEN).pt(BETWEEN);
        Some(lines.children(pinned).children(more))
    }

    fn render_pinned_page(&self, its: &Listed, cx: &mut Context<Self>) -> Stateful<Div> {
        let (extension, place) = (its.extension, its.place);
        let group = SharedString::from(format!("page-{extension}"));
        let id = SharedString::from(format!("unpin-{extension}"));
        let says = format!("Unpin {}", its.name);
        let unpin = ui::icon_button(id, "pin-off", says, &self.holes, cx)
            .size(UNPIN)
            .hide_until_focused(look(cx).focus)
            .group_hover(group.clone(), |style| style.opacity(1.))
            .on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                shell.pin_page(extension, false, cx);
            }));
        let on = self.is_at_page(its);
        let icon = ui::known_icon(&its.icon);
        line(group.clone(), icon, its.name.clone(), "", on, cx)
            .group(group)
            .child(div().ml_auto().mr(px(-3.)).flex_none().child(unpin))
            .on_click(cx.listener(move |shell, _, window, cx| {
                shell.go_to_found(place, window, cx);
            }))
    }

    pub fn page_lines(&self, cx: &App) -> Vec<Line> {
        let all = self.in_sidebar(cx);
        let index = &self.hub.read(cx).index;
        let project = all.project.map(|id| project_name(index, id));
        let groups = [
            ("Across your projects".to_owned(), &all.of_accounts),
            (
                format!("In {}", project.unwrap_or_default()),
                &all.of_a_project,
            ),
        ];
        let groups = groups.into_iter().filter(|(_, its)| !its.is_empty());
        let lines = groups.flat_map(|(name, its)| {
            let lines = its.iter().map(|its| {
                let place = its.place;
                Line {
                    icon: Some(ui::known_icon(&its.icon)),
                    place: Some(place),
                    right: its.by.clone(),
                    also: its.by.clone(),
                    pin: Some((its.extension, its.is_pinned)),
                    ..Line::new(its.name.clone(), move |shell, window, cx| {
                        shell.go_to_found(place, window, cx);
                    })
                }
            });
            [Line::heading(name)].into_iter().chain(lines)
        });
        lines.collect()
    }

    pub fn render_pin(
        &self,
        at: usize,
        name: &str,
        (extension, is_pinned): (ExtensionId, bool),
        chosen: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let (icon, does) = match is_pinned {
            true => ("pinned", "Unpin"),
            false => ("pin", "Pin"),
        };
        let icon = ui::icon(icon).size(px(14.)).text_color(look.quiet);
        let says = format!("{does} {name}");
        ui::icon_button_with(icon, ("pin", at), says, &self.holes, cx)
            .size(UNPIN)
            .when(!chosen && !is_pinned, |pin| {
                pin.hide_until_focused(look.focus)
            })
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .on_action(cx.listener(move |shell, _: &Confirm, _, cx| {
                shell.pin_page(extension, !is_pinned, cx);
            }))
            .on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                shell.pin_page(extension, !is_pinned, cx);
            }))
    }
}
