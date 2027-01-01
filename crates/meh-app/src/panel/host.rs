use super::{code, line_scroll::Line, prompts::Typed};
use crate::{
    app_state::AppState,
    overlays::{Line as MenuLine, Sits},
    shell::{At, Shell},
    ui,
};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::{
    drafts::{Of, Posted},
    project_icon::{self, ProjectIcon},
    views::{SelectControl, To},
};
use meh_proto::ui::{PageDestination, PromptTarget, html_page::sanitize_prompt};
use serde_json::Value;
use std::{collections::BTreeMap, rc::Rc};

#[derive(Clone, Debug, PartialEq)]
pub struct Seen {
    pub from: String,
    pub at: Option<Value>,
}

pub type Clicked = Option<Seen>;
pub type InputsInView = BTreeMap<String, Entity<InputState>>;
pub(crate) type ClickFn = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
pub(crate) type RunFn = Box<dyn Fn(&mut Window, &mut App)>;
pub(crate) type LinkFn = Box<dyn Fn(&str, &mut Window, &mut App) + Send + Sync>;

pub(crate) struct TypedSubscription<'a> {
    pub field: &'a Entity<InputState>,
    pub its: String,
    pub typed: Rc<Typed>,
    pub clicked: Clicked,
    pub draft: Option<Of>,
}

pub(crate) trait ViewHost {
    fn hub(&self) -> Entity<AppState>;
    fn holes(&self) -> ui::Holes;
    fn spots(&self) -> ui::Spots;
    fn meter_scope(&self) -> String;
    fn view_now(&self) -> Clicked;
    fn project_icon(&self, _cx: &App) -> Option<ProjectIcon> {
        None
    }
    fn waits_in_view(&self, cx: &App) -> bool;
    fn picked_in_view(&self, _key: &str) -> Option<Option<&Value>> {
        None
    }
    fn is_slow_in_view(&self) -> bool {
        false
    }
    fn inputs_in_view(&mut self) -> &mut InputsInView;
    fn draft_of_typed(&self, _typed: &Typed) -> Option<Of> {
        None
    }

    fn on_open(&self, to: To, clicked: Clicked) -> ClickFn;
    fn on_open_destination(&self, _destination: PageDestination) -> ClickFn {
        Box::new(|_, _, _| {})
    }
    fn on_sign_in(&self) -> ClickFn {
        Box::new(|_, _, _| {})
    }
    fn on_open_link(&self, url: String) -> ClickFn;
    fn on_open_link_url(&self) -> LinkFn;
    fn on_copy(&self, text: String) -> ClickFn {
        Box::new(move |_, _, cx| {
            cx.stop_propagation();
            #[expect(
                clippy::disallowed_methods,
                reason = "default fallback when ViewHost doesn't override"
            )]
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        })
    }
    fn on_open_prompt(&self, prompt: PromptTarget) -> ClickFn;
    fn on_act(
        &self,
        action: Value,
        confirm: Option<String>,
        danger: bool,
        label: String,
        clicked: Clicked,
    ) -> ClickFn;
    fn on_pick_menu(
        &self,
        id: SharedString,
        its: SelectControl,
        key: String,
        chosen: Option<Value>,
        clicked: Clicked,
    ) -> ClickFn;
    fn on_send_typed(&self, its: String, typed: Rc<Typed>, clicked: Clicked) -> RunFn;
    fn subscribe_input_change(&self, field: &Entity<InputState>, window: &mut Window, cx: &mut App);
    fn subscribe_typed(&self, sub: TypedSubscription<'_>, window: &mut Window, cx: &mut App);

    fn render_panel_diff(
        &mut self,
        _path: &str,
        _text: &str,
        _key: &str,
        _cx: &App,
    ) -> Option<AnyElement> {
        None
    }

    fn code_highlight(&self, _path: &str, _line: u32) -> Option<(&Line, &ScrollHandle)> {
        None
    }

    fn trail_last_label(&self) -> Option<&str> {
        None
    }

    fn is_marked(&self, _open: Option<&Value>) -> bool {
        false
    }

    fn brings_marked_into_view(&self) -> Option<AnyElement> {
        None
    }

    fn render_file(&self, _path: &str, _cx: &App) -> AnyElement {
        div().into_any_element()
    }

    fn reply_menu_handler(&self) -> Option<code::ReplyMenuTarget> {
        None
    }
}

pub(crate) struct ShellViewHost<'a> {
    shell: &'a mut Shell,
    entity: Entity<Shell>,
}

impl<'a> ShellViewHost<'a> {
    pub(crate) fn new(shell: &'a mut Shell, entity: Entity<Shell>) -> Self {
        Self { shell, entity }
    }
}

impl ViewHost for ShellViewHost<'_> {
    fn hub(&self) -> Entity<AppState> {
        self.shell.hub.clone()
    }

    fn holes(&self) -> ui::Holes {
        self.shell.holes.clone()
    }

    fn spots(&self) -> ui::Spots {
        self.shell.spots.clone()
    }

    fn meter_scope(&self) -> String {
        format!("{:?}", self.shell.at)
    }

    fn view_now(&self) -> Clicked {
        self.shell.view_now()
    }

    fn project_icon(&self, cx: &App) -> Option<ProjectIcon> {
        let At::Extension(project, ..) = self.shell.at else {
            return None;
        };
        project_icon::of(&self.shell.hub.read(cx).index.state.projects, project)
    }

    fn waits_in_view(&self, cx: &App) -> bool {
        self.shell.waits_in_view(cx)
    }

    fn picked_in_view(&self, key: &str) -> Option<Option<&Value>> {
        self.shell.picked_in_view(key)
    }

    fn is_slow_in_view(&self) -> bool {
        self.shell.is_slow_in_view()
    }

    fn inputs_in_view(&mut self) -> &mut InputsInView {
        self.shell.inputs_in_view()
    }

    fn on_open(&self, to: To, clicked: Clicked) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, window, cx| {
            let to = to.clone();
            let clicked = clicked.clone();
            entity.update(cx, |shell, cx| match to {
                To::Thread(thread) => shell.go(At::Thread(thread), window, cx),
                To::View(open) => drop(shell.look_at(open, &clicked, window, cx)),
                To::Destination(destination) => shell.open_destination(destination, window, cx),
            });
        })
    }

    fn on_open_destination(&self, destination: PageDestination) -> ClickFn {
        let entity = self.entity.clone();
        Box::new(move |_, window, cx| {
            cx.stop_propagation();
            let destination = destination.clone();
            entity.update(cx, |shell, cx| {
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
            let source = prompt.source.clone();
            entity.update(cx, |shell, cx| {
                let (project, source) = match shell.at {
                    At::Extension(project, _, _) => (Some(project), None),
                    At::PageOfAccount(ext, _) | At::ExtensionSettings(ext) => (
                        None,
                        source
                            .map(|src| src.trim().to_owned())
                            .filter(|src| !src.is_empty())
                            .map(|src| (ext, src)),
                    ),
                    _ => (None, None),
                };
                shell.open_prompt_from_page(text, project, source, window, cx);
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
            entity.update(cx, |shell, cx| {
                if !shell.waits_in_view(cx) {
                    shell.acts_once_sure(
                        action.clone(),
                        confirm.as_deref(),
                        danger,
                        &label,
                        &clicked,
                        window,
                        cx,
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
        Box::new(move |_, window, cx| {
            let (id, its, key, chosen, clicked) = (
                id.clone(),
                its.clone(),
                key.clone(),
                chosen.clone(),
                clicked.clone(),
            );
            entity.update(cx, |shell, cx| {
                if shell.waits_in_view(cx) {
                    return;
                }
                let lines = its
                    .lines(chosen.as_ref())
                    .into_iter()
                    .map(|line| {
                        let (key, clicked) = (key.clone(), clicked.clone());
                        let (value, then) = (line.value, line.then);
                        MenuLine {
                            on: line.is_on,
                            icon: line.icon,
                            sits: match line.icon {
                                Some(_) => Sits::First,
                                None => Sits::default(),
                            },
                            ..MenuLine::new(line.label, move |shell, window, cx| {
                                shell.picks(
                                    value.clone(),
                                    then.clone(),
                                    &key,
                                    &clicked,
                                    window,
                                    cx,
                                );
                            })
                        }
                    })
                    .collect();
                let at = shell.spots.menu(id);
                shell.show_menu_of("", at, lines, window, cx);
            });
        })
    }

    fn on_send_typed(&self, its: String, typed: Rc<Typed>, clicked: Clicked) -> RunFn {
        let entity = self.entity.clone();
        Box::new(move |window, cx| {
            entity.update(cx, |shell, cx| {
                shell.send_typed(&its, &typed, &clicked, window, cx);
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
            draft,
        } = sub;
        window
            .subscribe(field, cx, move |field, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let _ = entity.update(cx, |shell, cx| {
                        shell.send_typed(&its, &typed, &clicked, window, cx);
                    });
                }
                if let Some(draft) = draft
                    .as_ref()
                    .filter(|_| matches!(event, InputEvent::Change))
                {
                    let _ = entity.update(cx, |shell, cx| shell.hub_types(draft, &field, cx));
                }
            })
            .detach();
    }
}

impl Shell {
    pub(super) fn look_at(
        &mut self,
        open: impl Into<Option<Value>>,
        clicked: &Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let open = open.into();
        match self.at {
            At::Extension(..) => {
                self.look_in_page(open.unwrap_or_default(), window, cx);
                true
            }
            at if at.draws_in_an_account() => {
                self.looks_in_its_view(open, clicked.as_ref(), window, cx)
            }
            _ => false,
        }
    }

    pub(super) fn acts(
        &mut self,
        action: Value,
        _said: Option<Posted>,
        clicked: &Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.at.draws_in_an_account() {
            self.act_in_its_settings(action, clicked.as_ref(), window, cx);
        }
    }

    pub(super) fn view_now(&self) -> Clicked {
        match self.at {
            At::Extension(..) => None,
            at if at.draws_in_an_account() => self.fields.its_view.seen(),
            _ => None,
        }
    }

    pub(super) fn waits_in_view(&self, _cx: &App) -> bool {
        match self.at {
            At::Extension(..) => self.in_projects.waits(),
            at if at.draws_in_an_account() => self.fields.its_view.waits(),
            _ => false,
        }
    }

    pub(super) fn waits_for_action_in_view(&self, _cx: &App) -> bool {
        match self.at {
            At::Extension(..) => false,
            at if at.draws_in_an_account() => self.fields.its_view.waits_for_action(),
            _ => false,
        }
    }

    pub(super) fn picked_in_view(&self, key: &str) -> Option<Option<&Value>> {
        match self.at {
            At::Extension(..) => self.in_projects.picked_in(key),
            at if at.draws_in_an_account() => self.fields.its_view.picked_in(key),
            _ => None,
        }
    }

    pub(super) fn active_picked_in_view(&self, key: &str) -> Option<Option<&Value>> {
        match self.at {
            At::Extension(..) => self.in_projects.picked_in(key),
            at if at.draws_in_an_account() => self.fields.its_view.active_picked_in(key),
            _ => None,
        }
    }

    pub(super) fn has_failed_in_view(&self) -> bool {
        match self.at {
            At::Extension(..) => self.in_projects.has_failed(),
            at if at.draws_in_an_account() => self.fields.its_view.has_trouble(),
            _ => false,
        }
    }

    pub(super) fn is_slow_in_view(&self) -> bool {
        match self.at {
            At::Extension(..) => self.in_projects.is_slow(),
            at if at.draws_in_an_account() => self.fields.its_view.is_slow(),
            _ => false,
        }
    }

    pub(super) fn inputs_in_view(&mut self) -> &mut InputsInView {
        &mut self.fields.in_view
    }
}
