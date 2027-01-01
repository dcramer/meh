use super::{
    super::artifact_menu::ArtifactMenuPlace,
    parts::{OverviewRow, OverviewSection, Tone, dot, section_action, section_toggle},
};
use crate::{shell::Shell, tab_drag::DragFrom, theme::look, ui, ui::Ring as _};
use gpui_kit::{prelude::FluentBuilder as _, *};
use meh_client::{
    artifact_menu::pin_action, artifact_store::thread_artifacts_filtered, formatting, now_ms,
    tabs::Tab,
};
use meh_link::api::Scope;
use meh_proto::{artifact::ArtifactSummary, id::ThreadId};

const MOST_ARTIFACTS: usize = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::panel) struct ArtifactsShown {
    pub all: bool,
    pub archived: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct ArtifactList {
    count: usize,
    rows: usize,
    all: Option<String>,
    can_show_fewer: bool,
    archived: Option<String>,
}

impl ArtifactList {
    fn of(current: usize, archived: usize, shown: ArtifactsShown) -> Self {
        let count = match shown.archived {
            true => current + archived,
            false => current,
        };
        let has_more = count > MOST_ARTIFACTS;
        let is_limited = has_more && !shown.all && !shown.archived;
        let archived = (archived > 0).then(|| match shown.archived {
            true => "Hide archived".to_owned(),
            false => format!("Show archived ({archived})"),
        });
        Self {
            count,
            rows: if is_limited { MOST_ARTIFACTS } else { count },
            all: is_limited.then(|| format!("All {count}")),
            can_show_fewer: has_more && shown.all && !shown.archived,
            archived,
        }
    }
}

impl Shell {
    pub(super) fn render_artifacts(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let thread = self.side.thread?;
        let shown = self.side.artifacts_shown;
        let (list, artifacts) = {
            let index = &self.hub.read(cx).index;
            let all = thread_artifacts_filtered(index, thread, true);
            let is_archived = |its: &&&ArtifactSummary| its.archived_at_ms.is_some();
            let archived = all.iter().filter(is_archived).count();
            let list = ArtifactList::of(all.len() - archived, archived, shown);
            let artifacts = all
                .into_iter()
                .filter(|its| shown.archived || its.archived_at_ms.is_none())
                .take(list.rows)
                .map(|its| {
                    let pinned = index.state.artifacts_pinned.get(&its.id);
                    (its.clone(), pinned == Some(&true))
                });
            let artifacts: Vec<_> = artifacts.collect();
            (list, artifacts)
        };
        if list.count == 0 && list.archived.is_none() {
            return None;
        }
        let rows = artifacts
            .into_iter()
            .map(|(its, is_pinned)| self.render_artifact(thread, &its, is_pinned, window, cx))
            .map(IntoElement::into_any_element)
            .collect();
        let archived = list.archived.map(|says| {
            section_toggle("overview-toggle-archived-artifacts", says, false, cx)
                .on_click(cx.listener(|shell, _, _, cx| {
                    let shown = &mut shell.side.artifacts_shown;
                    shown.archived = !shown.archived;
                    cx.notify();
                }))
                .into_any_element()
        });
        let all = list.all.map(|says| {
            section_action("all-artifacts", says, false, cx)
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.side.artifacts_shown.all = true;
                    cx.notify();
                }))
                .into_any_element()
        });
        let fewer = list.can_show_fewer.then(|| {
            section_toggle("fewer-artifacts", "Show fewer".to_owned(), false, cx)
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.side.artifacts_shown.all = false;
                    cx.notify();
                }))
                .into_any_element()
        });
        let section = OverviewSection::new("Artifacts");
        let section = match list.count {
            0 => section,
            count => section.count(count),
        };
        let section = section.action(archived).action(all).action(fewer);
        Some(section.rows(rows).render(cx))
    }

    fn render_artifact(
        &self,
        thread: ThreadId,
        its: &ArtifactSummary,
        is_pinned: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let look = look(cx);
        let id = its.id;
        let is_archived = its.archived_at_ms.is_some();
        let group = SharedString::from(format!("overview-artifact-{id}"));
        let spot = SharedString::from(format!("overview-artifact-spot-{id}"));
        let menu_spot = spot.clone();
        let more = ui::icon_button(
            SharedString::from(format!("overview-artifact-more-{id}")),
            "ellipsis",
            "More",
            &self.holes,
            cx,
        )
        .hide_until_focused(look.focus)
        .group_hover(group.clone(), |style| style.opacity(1.))
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            let at = shell.spots.menu(menu_spot.clone());
            let place = ArtifactMenuPlace::Overview { thread };
            shell.show_artifact_menu(id, place, at, window, cx);
        }));
        let hub = self.hub.read(cx);
        let can_pin = !is_archived && hub.may(Scope::Operate);
        let pin = pin_action(&hub.index, its).filter(|_| can_pin);
        let pin = pin.map(|action| {
            let item = action.item();
            ui::icon_button(
                SharedString::from(format!("overview-artifact-pin-{id}")),
                ui::known_icon(&item.icon),
                item.name,
                &self.holes,
                cx,
            )
            .when(!is_pinned, |pin| {
                pin.hide_until_focused(look.focus)
                    .group_hover(group.clone(), |style| style.opacity(1.))
            })
            .on_click(cx.listener(move |shell, _, window, cx| {
                cx.stop_propagation();
                shell.pin_artifact(id, !is_pinned, window, cx);
            }))
        });
        let when = formatting::ago(its.updated_at_ms, now_ms());
        let about = [
            is_archived.then(|| "Archived".to_owned()),
            Some(format!("v{}", its.latest_version)),
            Some(when).filter(|when| !when.is_empty()),
        ];
        let about: Vec<_> = about.into_iter().flatten().collect();
        let has_failed = its.has_errors && !is_archived;
        let tab = Tab::artifact(its);
        let drag = (!is_archived)
            .then(|| self.make_dragged_tab(tab.clone(), DragFrom::Overview, None, None, window, cx))
            .flatten();
        let tone = match is_archived {
            true => Tone::Faint,
            false => Tone::Usual,
        };
        OverviewRow::new(
            SharedString::from(format!("overview-artifact-row-{id}")),
            its.name.clone(),
        )
        .tone(tone)
        .tile(
            ui::known_icon(its.icon.as_deref().unwrap_or("layout-grid")),
            cx,
        )
        .beside_name(has_failed.then(|| dot(look.failed)))
        .line(about.join(" · "), cx)
        .action(pin)
        .action(Some(more))
        .pressable(cx)
        .group(group)
        .relative()
        .child(self.spots.record(spot.into()))
        .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
            let expanded = event.modifiers().secondary(cx) || event.modifiers().control;
            shell.open_tab_in(thread, tab.clone(), expanded, window, cx);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let place = ArtifactMenuPlace::Overview { thread };
                shell.show_artifact_menu(id, place, event.position, window, cx);
            }),
        )
        .when_some(drag, |row, drag| {
            row.on_drag(drag, self.tab_drag_constructor(cx))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn four_artifacts_show_until_all_or_the_archived_are_asked_for() {
        let of = |current, archived, all, shows_archived| {
            let shown = ArtifactsShown {
                all,
                archived: shows_archived,
            };
            let its = ArtifactList::of(current, archived, shown);
            (
                its.count,
                its.rows,
                its.all,
                its.can_show_fewer,
                its.archived,
            )
        };
        let says = |words: &str| Some(words.to_owned());
        assert_eq!(of(4, 0, false, false), (4, 4, None, false, None));
        assert_eq!(of(6, 0, false, false), (6, 4, says("All 6"), false, None));
        assert_eq!(of(6, 0, true, false), (6, 6, None, true, None));
        assert_eq!(
            of(6, 2, false, false),
            (6, 4, says("All 6"), false, says("Show archived (2)"))
        );
        assert_eq!(
            of(6, 2, false, true),
            (8, 8, None, false, says("Hide archived"))
        );
        assert_eq!(
            of(0, 2, false, false),
            (0, 0, None, false, says("Show archived (2)"))
        );
    }
}
