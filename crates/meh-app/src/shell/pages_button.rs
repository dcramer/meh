use super::Shell;
use crate::{
    Confirm,
    overlays::{Kind, Line, Overlay},
    theme::{button_ground, look},
    ui::{self, Ring as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::project_name;
use meh_link::api::{artifacts::PinArtifact, extensions::PinPage};
use meh_proto::{
    extension::{ExtensionId, PageId},
    id::ArtifactId,
};

const UNPIN: Pixels = px(22.);

impl Shell {
    pub fn pin_page(
        &mut self,
        extension: ExtensionId,
        page: Option<PageId>,
        pinned: bool,
        cx: &mut Context<Self>,
    ) {
        self.change(
            PinPage {
                extension,
                page,
                pinned,
            },
            cx,
        );
    }

    pub fn pin_artifact(
        &mut self,
        artifact: ArtifactId,
        pinned: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if pinned
            && self
                .hub
                .read(cx)
                .index
                .artifacts
                .get(&artifact)
                .is_some_and(|summary| summary.archived_at_ms.is_some())
        {
            self.cant("Restore an archived artifact before pinning it.", cx);
            return;
        }
        self.change(PinArtifact { artifact, pinned }, cx);
    }

    pub(crate) fn render_pages_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let all = self.hub.read(cx).pages_in_sidebar(self.at);
        if !all.has_more() {
            return None;
        }
        let is_open = matches!(
            self.over,
            Some(Overlay::List(ref list)) if matches!(list.kind, Kind::Pages(_))
        );
        let is_elsewhere =
            all.all().any(|its| !its.is_pinned && self.at.is_page(its)) && !self.shows_trouble;
        let on = is_open || is_elsewhere;
        let unpinned_unread = all.unpinned_unread();
        let says = match unpinned_unread {
            Some(unread)
                if matches!(
                    unread.tone,
                    Some(meh_proto::ui::Tone::Warn | meh_proto::ui::Tone::Bad)
                ) =>
            {
                "Pages, needs you"
            }
            Some(_) => "Pages, new",
            None => "Pages",
        };
        let look = look(cx);
        let ground = if on { look.pick } else { look.rail };
        let hover = Some((SharedString::from("pages-button"), button_ground(&look)));
        let icon_color = if on { look.text } else { look.quiet };
        let icon = ui::icon_with_dot(
            "layout-grid",
            px(16.),
            icon_color,
            unpinned_unread,
            (ground, hover),
            &look,
        );
        let button = ui::icon_button_with(icon, "pages", says, &self.holes, cx)
            .group("pages-button")
            .relative()
            .occlude()
            .when(on, |button| button.bg(look.pick))
            .child(self.spots.record("pages".into()))
            .on_click(cx.listener(|shell, _, window, cx| {
                if matches!(
                    shell.over,
                    Some(Overlay::List(ref list)) if matches!(list.kind, Kind::Pages(_))
                ) {
                    return shell.dismiss(window, cx);
                }
                let at = shell.spots.menu_from_the_left("pages");
                shell.show_list(Kind::Pages(at), window, cx);
            }));
        Some(button.into_any_element())
    }

    pub fn page_lines(&self, cx: &App) -> Vec<Line> {
        let all = self.hub.read(cx).pages_in_sidebar(self.at);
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
        let lines: Vec<Line> = groups
            .flat_map(|(name, its)| {
                let lines = its.iter().map(|its| {
                    let place = its.place;
                    Line {
                        icon: Some(ui::known_icon(&its.icon)),
                        unread: its.unread,
                        place: Some(place),
                        right: its.by.clone(),
                        also: its.by.clone(),
                        pin: Some((its.extension, its.page, its.is_pinned)),
                        ..Line::new(its.name.clone(), move |shell, window, cx| {
                            shell.go_to_found(place, window, cx);
                        })
                    }
                });
                [Line::heading(name)].into_iter().chain(lines)
            })
            .collect();
        lines
    }

    pub fn render_pin(
        &self,
        at: usize,
        name: &str,
        (extension, page, is_pinned): (ExtensionId, Option<PageId>, bool),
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
                shell.pin_page(extension, page, !is_pinned, cx);
            }))
            .on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                shell.pin_page(extension, page, !is_pinned, cx);
            }))
    }
}
