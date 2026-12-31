use super::{Line, Sits, dialog_body, then};
use crate::{
    app_state::AppState,
    cards::ArtifactExtensionAction,
    panel::{
        host::{ClickFn, Clicked, InputsInView, LinkFn, RunFn, Seen, TypedSubscription, ViewHost},
        prompts::Typed,
        view::{render_view, render_view_button},
    },
    question::{BadgeTone, dialog_badge},
    shell::{At, Shell},
    theme::look,
    ui,
};
use gpui_kit::{
    component::{
        FocusTrapElement as _,
        input::{InputEvent, InputState},
    },
    prelude::FluentBuilder as _,
    *,
};
use meh_client::{
    query::{Fresh, LiveQuery, Shows},
    views::{Clicks, SelectAction, SelectControl, To, places},
};
use meh_link::api::views::{ClickInArtifact, Inside, LookAtArtifact, Looked, Saw};
use meh_proto::{
    id::ArtifactId,
    ui::{Button, PageDestination, PromptTarget, View, html_page::sanitize_prompt},
};
use serde_json::Value;
use std::{collections::BTreeMap, rc::Rc, sync::Arc};

#[cfg(all(test, target_os = "linux"))]
mod tests;

const WIDTH: Pixels = px(500.);
const MAX_HEIGHT: Pixels = px(600.);
const MARGIN_X: Pixels = px(32.);
const MARGIN_Y: Pixels = px(48.);

fn split_dialog_footer(view: &View) -> (Option<View>, Option<Vec<Button>>) {
    if let View::Column { children } = view
        && let Some((View::Buttons { buttons }, rest)) = children.split_last()
        && !buttons.is_empty()
        && buttons.iter().all(|b| b.ask.is_none())
    {
        let body = (!rest.is_empty()).then(|| View::Column {
            children: rest.to_vec(),
        });
        return (body, Some(buttons.clone()));
    }
    (Some(view.clone()), None)
}

pub struct ArtifactExtensionDialog {
    pub opened: usize,
    pub artifact: ArtifactId,
    pub extension: String,
    pub name: String,
    pub icon: String,
    pub at: Option<Value>,
    pub look: LiveQuery<LookAtArtifact>,
    pub picked: BTreeMap<String, Option<Value>>,
    pub fields: InputsInView,
    pub focus: FocusHandle,
    pub scroll: ScrollHandle,
    was_in_index: bool,
}

impl ArtifactExtensionDialog {
    pub fn turn_to(&mut self, at: Option<Value>) {
        self.at = at.clone();
        self.look.turns_to(LookAtArtifact {
            artifact: self.artifact,
            extension: self.extension.clone(),
            at,
        });
    }

    pub fn looked(&self) -> (Shows<Looked>, Option<Arc<Looked>>) {
        let now = self.look.now();
        let looked = now.here().cloned();
        (now, looked)
    }

    pub fn seen(&self) -> Clicked {
        let (_, looked) = self.looked();
        Some(Seen {
            from: looked.map(|l| l.from.clone()).unwrap_or_default(),
            at: self.at.clone(),
        })
    }
}

struct ArtifactExtensionHost<'a> {
    shell: &'a mut Shell,
    entity: Entity<Shell>,
}

impl ViewHost for ArtifactExtensionHost<'_> {
    fn hub(&self) -> Entity<AppState> {
        self.shell.hub.clone()
    }

    fn holes(&self) -> ui::Holes {
        self.shell.holes.clone()
    }

    fn spots(&self) -> ui::Spots {
        self.shell.spots.clone()
    }

    fn on_panel_ground(&self) -> bool {
        true
    }

    fn meter_scope(&self) -> String {
        let Some(dialog) = &self.shell.artifact_extension else {
            return String::new();
        };
        format!("artifact:{}:{}", dialog.artifact, dialog.extension)
    }

    fn view_now(&self) -> Clicked {
        self.shell
            .artifact_extension
            .as_ref()
            .and_then(|d| d.seen())
    }

    fn waits_in_view(&self, cx: &App) -> bool {
        self.shell.is_artifact_extension_waiting(cx)
    }

    fn picked_in_view(&self, key: &str) -> Option<Option<&Value>> {
        self.shell
            .artifact_extension
            .as_ref()?
            .picked
            .get(key)
            .map(|v| v.as_ref())
    }

    fn inputs_in_view(&mut self) -> &mut InputsInView {
        &mut self
            .shell
            .artifact_extension
            .as_mut()
            .expect("artifact extension dialog open")
            .fields
    }

    fn on_open(&self, to: To, _clicked: Clicked) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, window, cx| {
            let to = to.clone();
            entity.update(cx, |shell, cx| match to {
                To::Thread(thread) => {
                    shell.artifact_extension = None;
                    shell.go(At::Thread(thread), window, cx);
                }
                To::View(open) => {
                    if let Some(dialog) = &mut shell.artifact_extension {
                        dialog.turn_to(Some(open));
                        cx.notify();
                    }
                }
                To::Destination(destination) => {
                    shell.artifact_extension = None;
                    shell.open_destination(destination, window, cx);
                }
            });
        })
    }

    fn on_open_destination(&self, destination: PageDestination) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, window, cx| {
            cx.stop_propagation();
            let destination = destination.clone();
            entity.update(cx, |shell, cx| {
                shell.artifact_extension = None;
                shell.open_destination(destination, window, cx);
            });
        })
    }

    fn on_open_link(&self, url: String) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, window, cx| {
            cx.stop_propagation();
            entity.update(cx, |shell, cx| shell.open_link(&url, window, cx));
        })
    }

    fn on_open_link_url(&self) -> LinkFn {
        let entity = self.entity.downgrade();
        Box::new(move |url, window, cx| {
            let _ = entity.update(cx, |shell, cx| shell.open_link(url, window, cx));
        })
    }

    fn on_copy(&self, text: String) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, _, cx| {
            cx.stop_propagation();
            #[expect(clippy::disallowed_methods, reason = "toast shows it was copied")]
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            entity.update(cx, |shell, cx| shell.done_unseen("Copied", cx));
        })
    }

    fn on_open_prompt(&self, prompt: PromptTarget) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, window, cx| {
            cx.stop_propagation();
            let text = sanitize_prompt(&prompt.text);
            if text.trim().is_empty() {
                return;
            }
            entity.update(cx, |shell, cx| {
                shell.open_prompt_from_page(text, None, None, window, cx);
            });
        })
    }

    fn on_act(
        &self,
        action: Value,
        confirm: Option<String>,
        danger: bool,
        label: String,
        clicked: Clicked,
    ) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, window, cx| {
            cx.stop_propagation();
            let (action, confirm, label, clicked) = (
                action.clone(),
                confirm.clone(),
                label.clone(),
                clicked.clone(),
            );
            entity.update(cx, |shell, cx| {
                if !shell.is_artifact_extension_waiting(cx) {
                    shell.run_artifact_extension_action(
                        action, confirm, danger, label, clicked, window, cx,
                    );
                }
            });
        })
    }

    fn on_pick_menu(
        &self,
        id: SharedString,
        its: SelectControl,
        key: String,
        chosen: Option<Value>,
        clicked: Clicked,
    ) -> ClickFn {
        let entity = self.entity.clone();
        let spots = self.spots();
        Box::new(move |_, window, cx| {
            let at = spots.menu(id.clone());
            let (its, key, chosen, clicked) =
                (its.clone(), key.clone(), chosen.clone(), clicked.clone());
            entity.update(cx, |shell, cx| {
                if shell.is_artifact_extension_waiting(cx) {
                    return;
                }
                let lines = its
                    .lines(chosen.as_ref())
                    .into_iter()
                    .map(|line| {
                        let key = key.clone();
                        let value = line.value;
                        let then = line.then;
                        let clicked = clicked.clone();
                        Line {
                            on: line.is_on,
                            icon: line.icon,
                            sits: match line.icon {
                                Some(_) => Sits::First,
                                None => Sits::default(),
                            },
                            ..Line::new(line.label, move |shell, window, cx| {
                                shell.pick_in_artifact_extension(
                                    key.clone(),
                                    value.clone(),
                                    then.clone(),
                                    clicked.clone(),
                                    window,
                                    cx,
                                );
                            })
                        }
                    })
                    .collect();
                shell.show_menu_of("", at, lines, window, cx);
            });
        })
    }

    fn on_send_typed(&self, its: String, typed: Rc<Typed>, clicked: Clicked) -> RunFn {
        let entity = self.entity.clone();
        Box::new(move |window, cx| {
            let (its, typed, clicked) = (its.clone(), typed.clone(), clicked.clone());
            entity.update(cx, |shell, cx| {
                shell.send_typed_in_artifact_extension(&its, &typed, clicked, window, cx);
            });
        })
    }

    fn subscribe_input_change(
        &self,
        field: &Entity<InputState>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let entity = self.entity.downgrade();
        window
            .subscribe(field, cx, move |_, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let _ = entity.update(cx, |_, cx| cx.notify());
                }
            })
            .detach();
    }

    fn subscribe_typed(&self, sub: TypedSubscription<'_>, window: &mut Window, cx: &mut App) {
        let entity = self.entity.downgrade();
        let TypedSubscription {
            field,
            its,
            typed,
            clicked,
            ..
        } = sub;
        window
            .subscribe(field, cx, move |_, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let (its, typed, clicked) = (its.clone(), typed.clone(), clicked.clone());
                    let _ = entity.update(cx, |shell, cx| {
                        shell.send_typed_in_artifact_extension(&its, &typed, clicked, window, cx);
                    });
                }
            })
            .detach();
    }
}

impl Shell {
    pub fn open_artifact_extension(
        &mut self,
        artifact: ArtifactId,
        extension: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.setup.is_some() {
            return;
        }
        self.fields.extensions.dialog = None;
        self.leave_over(window, cx);
        self.let_go_of_page(cx);
        let (name, icon, was_in_index) = {
            let hub = self.hub.read(cx);
            let place = places(&hub.index, Inside::Artifact).find(|p| p.extension == extension);
            let name = place
                .map(|p| p.name.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| hub.index.state.extension_name(&extension));
            let icon = place
                .map(|p| p.icon.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "globe".to_owned());
            let was_in_index = hub.index.artifacts.contains_key(&artifact);
            (name, icon, was_in_index)
        };
        let opened = self.next_opened();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let look = self.hub.read(cx).board.shows(LookAtArtifact {
            artifact,
            extension: extension.clone(),
            at: None,
        });
        self.artifact_extension = Some(ArtifactExtensionDialog {
            opened,
            artifact,
            extension,
            name,
            icon,
            at: None,
            look,
            picked: BTreeMap::new(),
            fields: BTreeMap::new(),
            focus,
            scroll: ScrollHandle::new(),
            was_in_index,
        });
        cx.notify();
    }

    pub fn close_artifact_extension_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let was_open = self.artifact_extension.take().is_some();
        if was_open {
            self.leave_over(window, cx);
            self.focus_main(window, cx);
            cx.notify();
        }
        was_open
    }

    pub fn has_artifact_extension_dialog(&self) -> bool {
        self.artifact_extension.is_some()
    }

    pub fn artifact_extension_dialog_focus(&self) -> Option<FocusHandle> {
        self.artifact_extension
            .as_ref()
            .map(|dialog| dialog.focus.clone())
    }

    pub fn focus_artifact_extension_dialog(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.artifact_extension
            .as_ref()
            .inspect(|dialog| dialog.focus.focus(window, cx))
            .is_some()
    }

    pub fn follow_artifact_extension_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = &mut self.artifact_extension else {
            return;
        };
        let artifact = dialog.artifact;
        let extension = dialog.extension.clone();
        let was_in_index = dialog.was_in_index;
        let disconnected = self.is_disconnected(cx);
        let (in_index, views_loaded, place) = {
            let hub = self.hub.read(cx);
            let in_index = hub.index.artifacts.contains_key(&artifact);
            let views_loaded = hub.index.views.is_some();
            let place = places(&hub.index, Inside::Artifact)
                .find(|p| p.extension == extension)
                .map(|p| (p.name.clone(), p.icon.clone()));
            (in_index, views_loaded, place)
        };
        if let Some(dialog) = &mut self.artifact_extension {
            if in_index {
                dialog.was_in_index = true;
            }
            if let Some((name, icon)) = &place {
                if !name.is_empty() {
                    dialog.name.clone_from(name);
                }
                if !icon.is_empty() {
                    dialog.icon.clone_from(icon);
                }
            }
        }
        let artifact_deleted = !disconnected && was_in_index && !in_index;
        let extension_gone = !disconnected && views_loaded && place.is_none();
        if artifact_deleted || extension_gone {
            self.close_artifact_extension_dialog(window, cx);
        }
    }

    pub fn is_artifact_extension_waiting(&self, cx: &App) -> bool {
        let Some(dialog) = &self.artifact_extension else {
            return false;
        };
        let artifact = dialog.artifact;
        let extension = &dialog.extension;
        self.hub
            .read(cx)
            .board
            .is_doing(|click: &Clicks<ClickInArtifact>| {
                click.asked.artifact == artifact && &click.asked.extension == extension
            })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "action dispatch needs all context"
    )]
    pub(crate) fn run_artifact_extension_action(
        &mut self,
        action: Value,
        confirm: Option<String>,
        danger: bool,
        button: String,
        clicked: Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dialog) = &self.artifact_extension else {
            return;
        };
        let Some(clicked) = clicked else {
            return;
        };
        let opened = dialog.opened;
        let run = ArtifactExtensionAction {
            artifact: dialog.artifact,
            extension: dialog.extension.clone(),
            at: clicked.at,
            from: clicked.from,
            action,
        };
        if let Some(question) = confirm {
            let button = if button.is_empty() {
                "Continue".to_owned()
            } else {
                button
            };
            let run_after = then(move |shell, window, cx| {
                let is_same = shell
                    .artifact_extension
                    .as_ref()
                    .is_some_and(|dialog| dialog.opened == opened);
                if is_same {
                    shell.run_artifact_action(&run, window, cx);
                }
            });
            if danger {
                self.confirm_removal(question, "", vec![], &button, run_after, window, cx);
            } else {
                self.confirm(question, "", &button, run_after, window, cx);
            }
        } else {
            self.run_artifact_action(&run, window, cx);
        }
    }

    pub(crate) fn pick_in_artifact_extension(
        &mut self,
        key: String,
        value: Option<Value>,
        select_action: SelectAction,
        clicked: Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_artifact_extension_waiting(cx) {
            return;
        }
        if let Some(dialog) = &mut self.artifact_extension {
            dialog.picked.insert(key, value);
        }
        match select_action {
            SelectAction::Does(action) => {
                self.run_artifact_extension_action(
                    action,
                    None,
                    false,
                    String::new(),
                    clicked,
                    window,
                    cx,
                );
            }
            SelectAction::Opens(next_at) => {
                if let Some(dialog) = &mut self.artifact_extension {
                    dialog.turn_to(next_at);
                }
            }
        }
        cx.notify();
    }

    fn send_typed_in_artifact_extension(
        &mut self,
        its: &str,
        typed: &Typed,
        clicked: Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_artifact_extension_waiting(cx) {
            return;
        }
        let Some(field) = self
            .artifact_extension
            .as_ref()
            .and_then(|d| d.fields.get(its))
            .cloned()
        else {
            return;
        };
        let Ok(action) = typed.sends.takes(&field.read(cx).value()) else {
            return;
        };
        let initial = typed.initial.clone();
        field.update(cx, |field, cx| field.set_value(initial, window, cx));
        self.run_artifact_extension_action(
            action,
            typed.confirm.clone(),
            typed.danger,
            typed.button.clone(),
            clicked,
            window,
            cx,
        );
    }

    pub fn render_artifact_extension_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (opened, artifact, extension, title, icon, scroll, now, looked) = {
            let dialog = self.artifact_extension.as_ref()?;
            let (now, looked) = dialog.looked();
            (
                dialog.opened,
                dialog.artifact,
                dialog.extension.clone(),
                dialog.name.clone(),
                dialog.icon.clone(),
                dialog.scroll.clone(),
                now,
                looked,
            )
        };
        let look = look(cx);
        let subtitle = self
            .hub
            .read(cx)
            .index
            .artifacts
            .get(&artifact)
            .map(|s| s.name.clone())
            .filter(|s| !s.is_empty());
        let is_waiting = self.is_artifact_extension_waiting(cx);
        let is_loading = matches!(now.is(), Fresh::Coming) && looked.is_none();
        let error = match now.is() {
            Fresh::Failed(why) => Some(why),
            _ => None,
        };
        let icon_name = if ui::has_icon(&icon) {
            icon.as_str()
        } else {
            "globe"
        };

        let head_text = div()
            .flex()
            .flex_1()
            .min_w_0()
            .flex_col()
            .gap(px(2.))
            .child(
                div()
                    .truncate()
                    .text_size(px(16.))
                    .line_height(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(look.text)
                    .child(title.clone()),
            )
            .children(subtitle.map(|name| {
                ui::quiet(name, cx)
                    .truncate()
                    .text_size(px(13.))
                    .line_height(px(18.))
            }));

        let close = ui::icon_button("close-artifact-extension", "x", "Close", &self.holes, cx)
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.close_artifact_extension_dialog(window, cx);
            }));

        let header = div()
            .flex()
            .flex_none()
            .items_start()
            .justify_between()
            .gap(px(12.))
            .px(px(20.))
            .pt(px(18.))
            .pb(px(14.))
            .border_b_1()
            .border_color(look.line)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_start()
                    .gap(px(12.))
                    .child(dialog_badge(icon_name, BadgeTone::Plain, cx))
                    .child(head_text),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .when(is_waiting, |row| row.child(ui::spinner(&look)))
                    .child(close),
            );

        let (body_content, footer): (Option<AnyElement>, Option<AnyElement>) =
            if let Some(looked) = looked {
                match &looked.is {
                    Saw::View(view) => {
                        let (body_view, footer_buttons) = split_dialog_footer(view);
                        let entity = cx.entity();
                        let mut host = ArtifactExtensionHost {
                            shell: self,
                            entity,
                        };
                        let key = format!("artifact-ext-{extension}");
                        let body_el = body_view
                            .map(|body| render_view(&mut host, &body, key.clone(), window, cx));
                        let footer_el = footer_buttons.map(|buttons| {
                            let footer_bg = look.pop.blend(look.ink.opacity(0.45));
                            let mut left = Vec::new();
                            let mut right = Vec::new();
                            for (at, button) in buttons.iter().enumerate() {
                                let btn_key = format!("{key}.footer.{at}");
                                let el = render_view_button(&host, button, btn_key, cx);
                                if button.danger && !button.primary {
                                    left.push(el.into_any_element());
                                } else {
                                    right.push(el.into_any_element());
                                }
                            }
                            let has_left = !left.is_empty();
                            let row = div()
                                .flex()
                                .flex_wrap()
                                .flex_none()
                                .items_center()
                                .gap(px(8.))
                                .px(px(20.))
                                .py(px(12.))
                                .border_t_1()
                                .border_color(look.line)
                                .bg(footer_bg);
                            if has_left {
                                row.justify_between()
                                    .child(
                                        div()
                                            .flex()
                                            .flex_none()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(8.))
                                            .ml(px(-ui::BUTTON_SIDES))
                                            .children(left),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_none()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(8.))
                                            .children(right),
                                    )
                                    .into_any_element()
                            } else {
                                row.justify_end().children(right).into_any_element()
                            }
                        });
                        (body_el, footer_el)
                    }
                    Saw::Failed(why) => (Some(ui::trouble_line(why, cx).into_any_element()), None),
                }
            } else if let Some(why) = error {
                (Some(ui::trouble_line(&why, cx).into_any_element()), None)
            } else if is_loading {
                (
                    Some(
                        div()
                            .py(px(12.))
                            .child(ui::busy("Loading", cx))
                            .into_any_element(),
                    ),
                    None,
                )
            } else {
                (None, None)
            };

        let focus = self.artifact_extension.as_ref()?.focus.clone();
        let size = window.viewport_size();
        let width = WIDTH.min((size.width - MARGIN_X).max(px(280.)));
        let max_height = MAX_HEIGHT.min((size.height - MARGIN_Y).max(px(200.)));

        let body = body_content.map(|content| {
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .flex_col()
                .px(px(20.))
                .py(px(16.))
                .child(dialog_body(
                    "artifact-extension-body",
                    vec![content],
                    &scroll,
                    cx,
                ))
        });

        let box_ = ui::popup(cx)
            .shadow(ui::modal_shadow(cx))
            .focus_trap("artifact-extension-dialog", &focus)
            .key_context("Dialog")
            .role(Role::Dialog)
            .aria_label(title)
            .w(width)
            .max_h(max_height)
            .p_0()
            .overflow_hidden()
            .child(header)
            .children(body)
            .children(footer)
            .on_mouse_down_out(cx.listener(|shell, _, window, cx| {
                if shell.over.is_none() {
                    shell.close_artifact_extension_dialog(window, cx);
                }
            }));

        let box_ = ui::float(box_, ("artifact-extension-dialog", opened), &self.holes, cx);
        let element = ui::shade(cx)
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.))
            .child(box_);
        Some(deferred(element).with_priority(5).into_any_element())
    }
}
