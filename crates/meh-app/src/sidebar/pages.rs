use super::{BETWEEN, line_with_unread};
use crate::{
    Confirm,
    overlays::{Kind, Line, Overlay},
    shell::{At, Shell},
    theme::{button_ground, look},
    ui::{self, Ring as _},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{
    extensions::{InSidebar, Listed},
    project_name,
    sidebar::Place,
};
use meh_link::api::{artifacts::PinArtifact, extensions::PinPage};
use meh_proto::{
    extension::{ExtensionId, PageId},
    id::ArtifactId,
};

const UNPIN: Pixels = px(22.);

impl Shell {
    fn in_sidebar(&self, cx: &App) -> InSidebar {
        let hub = self.hub.read(cx);
        InSidebar::new(&hub.index, &self.pages(cx), hub.prefs.last_project)
    }

    fn is_at_page(&self, its: &Listed) -> bool {
        let is_it = match (self.at, its.place) {
            (At::Extension(_, id, page), Place::Extension(_, its, its_page)) => {
                (id, page) == (its, its_page)
            }
            (At::PageOfAccount(id, page), Place::PageOfAccount(its, its_page)) => {
                (id, page) == (its, its_page)
            }
            _ => false,
        };
        is_it && !self.shows_trouble
    }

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
        let all = self.in_sidebar(cx);
        if !all.has_more() {
            return None;
        }
        let is_open = matches!(
            self.over,
            Some(Overlay::List(ref list)) if matches!(list.kind, Kind::Pages(_))
        );
        let is_elsewhere = all.all().any(|its| !its.is_pinned && self.is_at_page(its));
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

    pub(super) fn render_pages_of_extensions(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let all = self.in_sidebar(cx);
        let mut pinned: Vec<Stateful<Div>> = all
            .pinned()
            .map(|its| self.render_pinned_page(its, cx))
            .collect();
        let artifacts: Vec<_> = {
            let index = &self.hub.read(cx).index;
            if index.state.artifacts_pinned.is_empty() || index.artifacts.is_empty() {
                Vec::new()
            } else {
                let mut items: Vec<_> = index
                    .state
                    .artifacts_pinned
                    .iter()
                    .filter(|(_, is_pinned)| **is_pinned)
                    .filter_map(|(id, _)| index.artifacts.get(id))
                    .filter(|summary| summary.archived_at_ms.is_none())
                    .cloned()
                    .collect();
                items.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
                items
            }
        };
        for summary in artifacts {
            pinned.push(self.render_pinned_artifact(&summary, window, cx));
        }
        if pinned.is_empty() {
            return None;
        }
        let look = look(cx);
        let pin_lit = self.is_sidebar_pin_lit(cx);
        Some(
            div()
                .relative()
                .flex()
                .flex_col()
                .gap(BETWEEN)
                .pt(BETWEEN)
                .rounded(ui::corner::CARD)
                .when(pin_lit, |d| d.bg(look.pick))
                .child(self.record_sidebar_pin_bounds())
                .children(pinned),
        )
    }

    fn render_pinned_artifact(
        &self,
        summary: &meh_proto::artifact::ArtifactSummary,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let artifact = summary.id;
        let group = SharedString::from(format!("artifact-{artifact}"));
        let menu_spot = group.clone();
        let key_spot = group.clone();
        let more_id = SharedString::from(format!("pinned-artifact-more-{artifact}"));
        let more = ui::icon_button(more_id, "ellipsis", "More", &self.holes, cx)
            .size(UNPIN)
            .hide_until_focused(look(cx).focus)
            .group_hover(group.clone(), |style| style.opacity(1.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                let at = shell.spots.menu(menu_spot.clone());
                shell.show_artifact_menu(
                    artifact,
                    crate::panel::artifact_menu::ArtifactMenuPlace::SidebarPinned,
                    at,
                    window,
                    cx,
                );
            }));
        let on = self.at == At::Artifact(artifact) && !self.shows_trouble;
        let icon = ui::known_icon(summary.icon.as_deref().unwrap_or("layout-grid"));
        let drag = self.make_artifact_drag(artifact, window, cx);
        line_with_unread(
            group.clone(),
            (icon, None),
            summary.name.clone(),
            "",
            on,
            Some(group.clone()),
            cx,
        )
        .relative()
        .child(self.spots.record(group.into()))
        .child(div().ml_auto().mr(px(-3.)).flex_none().child(more))
        .on_key_down(cx.listener(move |shell, event: &KeyDownEvent, window, cx| {
            let pressed = &event.keystroke;
            if pressed.key == "menu" || (pressed.key == "f10" && pressed.modifiers.shift) {
                cx.stop_propagation();
                let at = shell.spots.menu(key_spot.clone());
                shell.show_artifact_menu(
                    artifact,
                    crate::panel::artifact_menu::ArtifactMenuPlace::SidebarPinned,
                    at,
                    window,
                    cx,
                );
            }
        }))
        .when_some(drag, |el, drag| {
            el.on_drag(drag, self.tab_drag_constructor(cx))
        })
        .on_click(cx.listener(move |shell, _, window, cx| {
            shell.open_artifact_from_place(artifact, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                window.prevent_default();
                shell.show_artifact_menu(
                    artifact,
                    crate::panel::artifact_menu::ArtifactMenuPlace::SidebarPinned,
                    event.position,
                    window,
                    cx,
                );
            }),
        )
    }

    fn render_pinned_page(&self, its: &Listed, cx: &mut Context<Self>) -> Stateful<Div> {
        let (extension, page, place) = (its.extension, its.page, its.place);
        let key = match page {
            None => extension.to_string(),
            Some(page) => format!("{extension}-{page}"),
        };
        let group = SharedString::from(format!("page-{key}"));
        let id = SharedString::from(format!("unpin-{key}"));
        let says = format!("Unpin {}", its.name);
        let unpin = ui::icon_button(id, "pin-off", says, &self.holes, cx)
            .size(UNPIN)
            .hide_until_focused(look(cx).focus)
            .group_hover(group.clone(), |style| style.opacity(1.))
            .on_click(cx.listener(move |shell, _, _, cx| {
                cx.stop_propagation();
                shell.pin_page(extension, page, false, cx);
            }));
        let on = self.is_at_page(its);
        let icon = ui::known_icon(&its.icon);
        line_with_unread(
            group.clone(),
            (icon, its.unread),
            its.name.clone(),
            "",
            on,
            Some(group),
            cx,
        )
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
