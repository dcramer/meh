use crate::{
    shell::Shell,
    theme::look,
    ui::{
        self, Weight,
        rows::{Row, panel, section},
        sentence,
    },
    ui_inspector,
};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_client::pasted_env::{self, PastedEnv};
use meh_link::{api::profiles::SetProfileEnv, shared::setting::CantSet};
use meh_proto::id::ProfileId;

const NAME_FIELD: &str = "NAME";
const VALUE_FIELD: &str = "Value";
const ABOUT: &str = "Passed to the agent on every device. Not for secrets.";

#[derive(Default)]
pub struct ProfileEnv {
    for_profile: Option<ProfileId>,
    name: Option<Entity<InputState>>,
    value: Option<Entity<InputState>>,
    trouble: Option<String>,
}

impl ProfileEnv {
    pub(crate) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        [&self.name, &self.value].into_iter().any(|field| {
            field
                .as_ref()
                .is_some_and(|field| field.read(cx).focus_handle(cx).is_focused(window))
        })
    }
}

impl Shell {
    pub(super) fn render_profile_env(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let env = self.hub.read(cx).index.state.profile_env(id);
        let existing: Vec<_> = env
            .iter()
            .map(|(name, value)| self.profile_env_row(id, name, value, cx))
            .collect();
        let add_row = self.render_add_profile_env(id, window, cx);
        let rows: Vec<_> = existing.into_iter().chain([add_row]).collect();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(section("Environment", rows))
            .child(ui::quiet(ABOUT, cx).px(px(4.)))
            .into_any_element()
    }

    fn profile_env_row(
        &self,
        id: ProfileId,
        name: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let key_for_edit = name.to_owned();
        let current_value = value.to_owned();
        let key_for_remove = name.to_owned();
        let remove = ui::icon_button(
            SharedString::from(format!("remove-env-{name}")),
            "x",
            format!("Remove {name}"),
            &self.holes,
            cx,
        )
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |shell, _, _, cx| {
            let _ = shell.save_profile_env(id, key_for_remove.clone(), None, cx);
        }));
        let value_shown = match value.is_empty() {
            true => "\"\"".to_owned(),
            false => value.to_owned(),
        };
        let row = Row::new(name.to_owned())
            .id(SharedString::from(format!("edit-env-{name}")))
            .title_mono(true)
            .a_thing()
            .state(value_shown, cx)
            .control(remove)
            .render(cx);
        ui::pressable_row(row, name.to_owned(), &look(cx))
            .relative()
            .on_click(cx.listener(move |shell, _, window, cx| {
                let key = key_for_edit.clone();
                let title = format!("Value for {key}");
                let run = move |shell: &mut Self,
                                next_value: String,
                                _: &mut Window,
                                cx: &mut Context<Self>| {
                    shell.save_profile_env(id, key.clone(), Some(next_value), cx)
                };
                shell.ask_for_verbatim(title, &current_value, "Save", run, window, cx);
            }))
    }

    fn render_add_profile_env(
        &mut self,
        id: ProfileId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if self.fields.profile_env.for_profile != Some(id) {
            self.fields.profile_env = ProfileEnv {
                for_profile: Some(id),
                ..ProfileEnv::default()
            };
        }
        let name = match &self.fields.profile_env.name {
            Some(field) => field.clone(),
            None => {
                let field = cx.new(|cx| InputState::new(window, cx).placeholder(NAME_FIELD));
                cx.subscribe_in(
                    &field,
                    window,
                    move |shell, _, event, window, cx| match event {
                        InputEvent::PressEnter { .. } => {
                            if let Some(value) = shell.fields.profile_env.value.clone() {
                                value.update(cx, |input, cx| input.focus(window, cx));
                            }
                        }
                        InputEvent::Change => {
                            shell.fields.profile_env.trouble = None;
                            shell.split_typed_env(id, window, cx);
                            cx.notify();
                        }
                        _ => {}
                    },
                )
                .detach();
                self.fields.profile_env.name = Some(field.clone());
                field
            }
        };
        let value = match &self.fields.profile_env.value {
            Some(field) => field.clone(),
            None => {
                let field = cx.new(|cx| InputState::new(window, cx).placeholder(VALUE_FIELD));
                cx.subscribe_in(
                    &field,
                    window,
                    move |shell, _, event, window, cx| match event {
                        InputEvent::PressEnter { .. } => shell.add_profile_env(id, window, cx),
                        InputEvent::Change => {
                            shell.fields.profile_env.trouble = None;
                            cx.notify();
                        }
                        _ => {}
                    },
                )
                .detach();
                self.fields.profile_env.value = Some(field.clone());
                field
            }
        };
        let trouble = self
            .fields
            .profile_env
            .trouble
            .as_deref()
            .map(|why| ui::trouble_line(why, cx));
        let shell = cx.weak_entity();
        let name_input = ui_inspector::field(
            "Environment variable name",
            ui::input(&name)
                .aria_label("Environment variable name")
                .on_paste(move |item, window, cx| {
                    let Some(text) = item.text() else {
                        return false;
                    };
                    shell
                        .update(cx, |shell, cx| {
                            shell.paste_profile_env(id, &text, window, cx)
                        })
                        .unwrap_or(false)
                }),
        );
        let value_input = ui_inspector::field(
            "Environment variable value",
            ui::input(&value).aria_label("Environment variable value"),
        );
        let add = ui::button("add-env", "Add", Weight::Plain, cx).on_click(
            cx.listener(move |shell, _, window, cx| shell.add_profile_env(id, window, cx)),
        );
        let line = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(name_input.flex_1().min_w_0())
            .child(value_input.flex_1().min_w_0())
            .child(add);
        let both = div().w_full().flex().flex_col().gap(px(8.));
        panel()
            .id("adds-profile-env")
            .child(both.child(line).children(trouble))
    }

    fn read_env(&self, id: ProfileId, text: &str, cx: &App) -> Option<PastedEnv> {
        let state = &self.hub.read(cx).index.state;
        pasted_env::read(state, id, text, meh_client::now_ms())
    }

    fn split_typed_env(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = &self.fields.profile_env.name else {
            return;
        };
        let typed = field.read(cx).value();
        match self.read_env(id, &typed, cx) {
            Some(PastedEnv::One { name, value }) if value.is_empty() => {
                self.fill_profile_env(name, value, window, cx);
            }
            _ => {}
        }
    }

    fn paste_profile_env(
        &mut self,
        id: ProfileId,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.read_env(id, text, cx) {
            Some(PastedEnv::One { name, value }) => {
                self.fields.profile_env.trouble = None;
                self.fill_profile_env(name, value, window, cx);
            }
            Some(PastedEnv::Several { changes, refused }) => {
                for change in changes {
                    self.change(change, cx);
                }
                self.fields.profile_env.trouble = refused;
                if let Some(field) = &self.fields.profile_env.name {
                    field.update(cx, |field, cx| field.set_value("", window, cx));
                }
            }
            None => return false,
        }
        cx.notify();
        true
    }

    fn fill_profile_env(
        &self,
        name: String,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let env = &self.fields.profile_env;
        if let Some(field) = &env.name {
            field.update(cx, |field, cx| field.set_value(name, window, cx));
        }
        if let Some(field) = &env.value {
            field.update(cx, |field, cx| {
                if !value.is_empty() {
                    field.set_value(value, window, cx);
                }
                field.focus(window, cx);
            });
        }
    }

    fn add_profile_env(&mut self, id: ProfileId, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(name_field), Some(value_field)) = (
            self.fields.profile_env.name.clone(),
            self.fields.profile_env.value.clone(),
        ) else {
            return;
        };
        let name = name_field.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return name_field.update(cx, |field, cx| field.focus(window, cx));
        }
        let value = value_field.read(cx).value().to_string();
        match self.save_profile_env(id, name, Some(value), cx) {
            Ok(()) => {
                self.fields.profile_env.trouble = None;
                name_field.update(cx, |field, cx| {
                    field.set_value("", window, cx);
                    field.focus(window, cx);
                });
                value_field.update(cx, |field, cx| field.set_value("", window, cx));
            }
            Err(why) => self.fields.profile_env.trouble = Some(why),
        }
        cx.notify();
    }

    fn save_profile_env(
        &self,
        id: ProfileId,
        name: String,
        value: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let request = SetProfileEnv {
            profile: id,
            name,
            value,
        };
        let mut state = self.hub.read(cx).index.state.clone();
        let refused = |error: CantSet| sentence(&error.to_string());
        state
            .show(&request, meh_client::now_ms())
            .map_err(refused)?;
        self.change(request, cx);
        Ok(())
    }
}
