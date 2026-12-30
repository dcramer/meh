use super::ArtifactCardView;
use crate::{
    app_state::AppState,
    cards::{ArtifactExtensionAction, CardEvent, CardMenuLine, RenderCardCtx},
    panel::{
        host::{ClickFn, Clicked, InputsInView, LinkFn, RunFn, Seen, TypedSubscription, ViewHost},
        prompts::Typed,
        view::render_view,
    },
    theme::look,
    ui,
    ui_inspector::Named as _,
};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::{
    query::{Fresh, LiveQuery, Shows},
    views::{Clicks, SelectAction, SelectControl, To},
};
use meh_link::api::views::{ClickInArtifact, LookAtArtifact, Looked, Saw};
use meh_proto::{id::ArtifactId, ui::PromptTarget};
use serde_json::Value;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, sync::Arc};
use tokio::sync::oneshot;

pub(super) struct ArtifactExtensionDrawer {
    pub(super) extension: String,
    pub(super) name: String,
    pub(super) at: Option<Value>,
    pub(super) look: LiveQuery<LookAtArtifact>,
    pub(super) picked: BTreeMap<String, Option<Value>>,
    pub(super) fields: InputsInView,
    pub(super) scroll: ScrollHandle,
}

impl ArtifactExtensionDrawer {
    pub(super) fn open(
        board: &meh_client::client_state::ClientState,
        artifact: ArtifactId,
        extension: String,
        name: String,
    ) -> Self {
        let look = board.shows(LookAtArtifact {
            artifact,
            extension: extension.clone(),
            at: None,
        });
        Self {
            extension,
            name,
            at: None,
            look,
            picked: BTreeMap::new(),
            fields: BTreeMap::new(),
            scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn turn_to(&mut self, artifact: ArtifactId, at: Option<Value>) {
        self.at = at.clone();
        self.look.turns_to(LookAtArtifact {
            artifact,
            extension: self.extension.clone(),
            at,
        });
    }

    pub(super) fn looked(&self) -> (Shows<Looked>, Option<Arc<Looked>>) {
        let now = self.look.now();
        let looked = now.here().cloned();
        (now, looked)
    }

    pub(super) fn seen(&self) -> Clicked {
        let (_, looked) = self.looked();
        Some(Seen {
            from: looked.map(|l| l.from.clone()).unwrap_or_default(),
            at: self.at.clone(),
        })
    }
}

struct ArtifactExtensionHost<'a> {
    card: &'a mut ArtifactCardView,
    entity: Entity<ArtifactCardView>,
    holes: ui::Holes,
    spots: ui::Spots,
}

impl ViewHost for ArtifactExtensionHost<'_> {
    fn hub(&self) -> Entity<AppState> {
        self.card.hub.clone()
    }

    fn holes(&self) -> ui::Holes {
        self.holes.clone()
    }

    fn spots(&self) -> ui::Spots {
        self.spots.clone()
    }

    fn meter_scope(&self) -> String {
        let ext = self
            .card
            .ext_drawer
            .as_ref()
            .map(|d| d.extension.as_str())
            .unwrap_or_default();
        format!("artifact:{}:{ext}", self.card.artifact)
    }

    fn view_now(&self) -> Clicked {
        self.card.ext_drawer.as_ref().and_then(|d| d.seen())
    }

    fn waits_in_view(&self, cx: &App) -> bool {
        self.card.is_ext_waiting(cx)
    }

    fn picked_in_view(&self, key: &str) -> Option<Option<&Value>> {
        self.card
            .ext_drawer
            .as_ref()?
            .picked
            .get(key)
            .map(|v| v.as_ref())
    }

    fn inputs_in_view(&mut self) -> &mut InputsInView {
        &mut self.card.ext_drawer.as_mut().expect("drawer open").fields
    }

    fn on_open(&self, to: To, _clicked: Clicked) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, _, cx| {
            let to = to.clone();
            entity.update(cx, |this, cx| match to {
                To::Thread(thread) => cx.emit(CardEvent::OpenThread(thread)),
                To::View(open) => {
                    let artifact = this.artifact;
                    if let Some(drawer) = &mut this.ext_drawer {
                        drawer.turn_to(artifact, Some(open));
                        cx.notify();
                    }
                }
                To::Destination(_) => {}
            });
        })
    }

    fn on_open_link(&self, url: String) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, _, cx| {
            cx.stop_propagation();
            entity.update(cx, |_, cx| cx.emit(CardEvent::OpenLink(url.clone())));
        })
    }

    fn on_open_link_url(&self) -> LinkFn {
        let entity = self.entity.downgrade();
        Box::new(move |url, _, cx| {
            let _ = entity.update(cx, |_, cx| cx.emit(CardEvent::OpenLink(url.to_owned())));
        })
    }

    fn on_copy(&self, text: String) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, _, cx| {
            cx.stop_propagation();
            entity.update(cx, |_, cx| {
                cx.emit(CardEvent::Copy(text.clone()));
                cx.emit(CardEvent::Done("Copied".into()));
            });
        })
    }

    fn on_open_prompt(&self, _prompt: PromptTarget) -> ClickFn {
        Box::new(|_: &ClickEvent, _: &mut Window, _: &mut App| {})
    }

    fn on_act(
        &self,
        action: Value,
        confirm: Option<String>,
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
            entity.update(cx, |this, cx| {
                if !this.is_ext_waiting(cx) {
                    this.run_ext_action(action, confirm, label, clicked, window, cx);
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
        let spots = self.spots.clone();
        Box::new(move |_, _, cx| {
            let at = spots.menu(id.clone());
            let (its, key, chosen, clicked) =
                (its.clone(), key.clone(), chosen.clone(), clicked.clone());
            entity.update(cx, |this, cx| {
                if this.is_ext_waiting(cx) {
                    return;
                }
                let entity = cx.entity();
                let lines = its
                    .lines(chosen.as_ref())
                    .into_iter()
                    .map(|line| {
                        let entity = entity.clone();
                        let key = key.clone();
                        let value = line.value;
                        let then = line.then;
                        let clicked = clicked.clone();
                        CardMenuLine {
                            label: line.label,
                            icon: line.icon,
                            project_icon: None,
                            on: line.is_on,
                            danger: false,
                            run: Rc::new(move |window, cx| {
                                let (key, value, then, clicked) =
                                    (key.clone(), value.clone(), then.clone(), clicked.clone());
                                entity.update(cx, |this, cx| {
                                    let artifact = this.artifact;
                                    if let Some(drawer) = &mut this.ext_drawer {
                                        drawer.picked.insert(key, value);
                                    }
                                    match then {
                                        SelectAction::Does(action) => {
                                            this.run_ext_action(
                                                action,
                                                None,
                                                String::new(),
                                                clicked,
                                                window,
                                                cx,
                                            );
                                        }
                                        SelectAction::Opens(next_at) => {
                                            if let Some(drawer) = &mut this.ext_drawer {
                                                drawer.turn_to(artifact, next_at);
                                            }
                                        }
                                    }
                                    cx.notify();
                                });
                            }),
                        }
                    })
                    .collect();
                cx.emit(CardEvent::ShowMenu {
                    title: "",
                    at,
                    lines,
                });
            });
        })
    }

    fn on_send_typed(&self, its: String, typed: Rc<Typed>, clicked: Clicked) -> RunFn {
        let entity = self.entity.clone();
        Box::new(move |window, cx| {
            let (its, typed, clicked) = (its.clone(), typed.clone(), clicked.clone());
            entity.update(cx, |this, cx| {
                if this.is_ext_waiting(cx) {
                    return;
                }
                let Some(field) = this
                    .ext_drawer
                    .as_ref()
                    .and_then(|d| d.fields.get(&its))
                    .cloned()
                else {
                    return;
                };
                let Ok(action) = typed.sends.takes(&field.read(cx).value()) else {
                    return;
                };
                let initial = typed.initial.clone();
                field.update(cx, |field, cx| field.set_value(initial, window, cx));
                this.run_ext_action(
                    action,
                    typed.confirm.clone(),
                    typed.button.clone(),
                    clicked,
                    window,
                    cx,
                );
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
                    let _ = entity.update(cx, |this, cx| {
                        if this.is_ext_waiting(cx) {
                            return;
                        }
                        let Some(field) = this
                            .ext_drawer
                            .as_ref()
                            .and_then(|d| d.fields.get(&its))
                            .cloned()
                        else {
                            return;
                        };
                        let Ok(action) = typed.sends.takes(&field.read(cx).value()) else {
                            return;
                        };
                        let initial = typed.initial.clone();
                        field.update(cx, |field, cx| field.set_value(initial, window, cx));
                        this.run_ext_action(
                            action,
                            typed.confirm.clone(),
                            typed.button.clone(),
                            clicked,
                            window,
                            cx,
                        );
                    });
                }
            })
            .detach();
    }
}

impl ArtifactCardView {
    pub(super) fn is_ext_waiting(&self, cx: &App) -> bool {
        let Some(drawer) = &self.ext_drawer else {
            return false;
        };
        let artifact = self.artifact;
        let extension = &drawer.extension;
        self.hub
            .read(cx)
            .board
            .is_doing(|click: &Clicks<ClickInArtifact>| {
                click.asked.artifact == artifact && &click.asked.extension == extension
            })
    }

    pub(super) fn run_ext_action(
        &mut self,
        action: Value,
        confirm: Option<String>,
        button: String,
        clicked: Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drawer) = &self.ext_drawer else {
            return;
        };
        let Some(clicked) = clicked else {
            return;
        };
        let artifact = self.artifact;
        let extension = drawer.extension.clone();
        let emit = move |cx: &mut Context<Self>| {
            cx.emit(CardEvent::RunArtifactAction(Box::new(
                ArtifactExtensionAction {
                    artifact,
                    extension,
                    at: clicked.at,
                    from: clicked.from,
                    action,
                },
            )));
        };
        let Some(question) = confirm else {
            return emit(cx);
        };
        let (sure, is_sure) = oneshot::channel();
        cx.emit(CardEvent::Confirm {
            question,
            button,
            reply: RefCell::new(Some(sure)),
        });
        cx.spawn_in(window, async move |this, cx| {
            if is_sure.await.is_ok() {
                let _ = this.update(cx, |_, cx| emit(cx));
            }
        })
        .detach();
    }

    pub(super) fn render_extension_drawer(
        &mut self,
        ctx: &RenderCardCtx<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look_now = look(cx);
        let colours = look_now.its.colours;
        let Some(drawer) = &self.ext_drawer else {
            return div().into_any_element();
        };
        let title = drawer.name.clone();
        let extension = drawer.extension.clone();
        let scroll = drawer.scroll.clone();
        let (now, looked) = drawer.looked();
        let is_loading = matches!(now.is(), Fresh::Coming) && looked.is_none();
        let error = match now.is() {
            Fresh::Failed(why) => Some(why),
            _ => None,
        };

        let header = div()
            .w_full()
            .px(px(14.))
            .py(px(10.))
            .border_b_1()
            .border_color(look_now.line)
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(colours.text.0))
                    .child(title),
            )
            .child(
                div()
                    .id("artifact-ext-close")
                    .named("Close extension drawer")
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(colours.raise_2.0)))
                    .text_size(px(12.))
                    .text_color(rgb(colours.quiet.0))
                    .on_click(cx.listener(|this, _, _, cx| this.close_extension(cx)))
                    .child("Close"),
            );

        let body: AnyElement = if let Some(looked) = looked {
            match &looked.is {
                Saw::View(view) => {
                    let view = view.clone();
                    let entity = cx.entity();
                    let mut host = ArtifactExtensionHost {
                        card: self,
                        entity,
                        holes: ctx.holes.clone(),
                        spots: ctx.spots.clone(),
                    };
                    let key = format!("artifact-ext-{extension}");
                    let content = render_view(&mut host, &view, key, window, cx);
                    div()
                        .id("artifact-ext-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .p(px(16.))
                        .child(content)
                        .into_any_element()
                }
                Saw::Failed(why) => div()
                    .p(px(24.))
                    .child(ui::quiet(why.clone(), cx))
                    .into_any_element(),
            }
        } else if let Some(why) = error {
            div()
                .p(px(24.))
                .child(ui::quiet(why, cx))
                .into_any_element()
        } else if is_loading {
            div()
                .p(px(24.))
                .child(ui::quiet("Loading…", cx))
                .into_any_element()
        } else {
            div().p(px(24.)).into_any_element()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(colours.panel.0))
            .child(header)
            .child(body)
            .into_any_element()
    }
}
