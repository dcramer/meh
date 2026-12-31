use crate::{
    CloseTabOrWindow, keys,
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_proto::id::ThreadId;
use std::time::Duration;

#[cfg(all(test, target_os = "linux"))]
mod tests;

const RETURNS_FOCUS_AFTER: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeySource {
    Conversation(ThreadId),
    ExtensionPage,
    ExtensionTab,
    #[cfg(target_os = "linux")]
    Preview,
}

enum PageKey {
    Escape,
    Shortcut(Box<dyn Action>),
    Edit(ThreadId, Keystroke),
}

fn keystroke(key: &str, modifiers: Modifiers) -> Keystroke {
    let name = match key {
        " " => "space".into(),
        key => key.trim_start_matches("Arrow").to_lowercase(),
    };
    let typed = (key.chars().count() == 1 && !modifiers.control && !modifiers.platform)
        .then(|| key.to_owned());
    Keystroke {
        modifiers,
        key: name,
        key_char: typed,
    }
}

fn resolve(source: KeySource, pressed: Keystroke) -> Option<PageKey> {
    if pressed.key == "escape" && !pressed.modifiers.modified() {
        return Some(PageKey::Escape);
    }
    let shortcut = keys::shortcut(&pressed);
    match source {
        KeySource::Conversation(thread) => Some(match shortcut {
            Some(action) => PageKey::Shortcut(action),
            None => PageKey::Edit(thread, pressed),
        }),
        _ => shortcut
            .filter(|action| keys::is_allowed_from_extensions(&**action))
            .map(PageKey::Shortcut),
    }
}

impl Shell {
    pub fn covers_pages(&self, source: KeySource, cx: &App) -> bool {
        let is_typing_a_skill =
            matches!(source, KeySource::Conversation(_)) && self.is_offering_skills();
        self.over.is_some() && !is_typing_a_skill
            || self.setup.is_some()
            || self.has_extension_dialog()
            || self.has_artifact_extension_dialog()
            || self.letting_in.is_some()
            || self.hub.read(cx).shut_out().is_some()
    }

    pub fn shades_pages(&self, cx: &App) -> bool {
        self.setup.is_some()
            || self.has_extension_dialog()
            || self.has_artifact_extension_dialog()
            || matches!(self.over, Some(crate::overlays::Overlay::Skill(_)))
            || self.hub.read(cx).shut_out().is_some()
    }

    pub fn key_from_page(
        &mut self,
        source: KeySource,
        key: &str,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.covers_pages(source, cx) {
            return self.let_go_of_page(cx);
        }
        let pressed = keystroke(key, modifiers);
        let is_from_us = matches!(source, KeySource::Conversation(_));
        if is_from_us && self.takes_while_talking(&pressed, window, cx) {
            return;
        }
        let Some(key_of_page) = resolve(source, pressed) else {
            return;
        };
        if !is_from_us && matches!(key_of_page, PageKey::Escape) {
            return self.escape_from_extension(window, cx);
        }
        let does_nothing = match &key_of_page {
            PageKey::Edit(thread, _) => self.at != At::Thread(*thread),
            PageKey::Shortcut(action) => {
                source == KeySource::ExtensionPage && action.partial_eq(&CloseTabOrWindow)
            }
            PageKey::Escape => false,
        };
        if does_nothing {
            return;
        }
        self.point_top(window, cx);
        if !matches!(key, "F4" | "F11") {
            self.taking_keys = cx.spawn_in(window, async move |shell, cx| {
                cx.background_executor().timer(RETURNS_FOCUS_AFTER).await;
                let _ = shell.update(cx, |shell, cx| shell.let_go_of_page(cx));
            });
        }
        match key_of_page {
            PageKey::Escape => self.escape("page", window, cx),
            PageKey::Shortcut(action) if !is_from_us && action.partial_eq(&CloseTabOrWindow) => {
                self.close_active_tab(window, cx);
            }
            PageKey::Shortcut(action) => self.run_shortcut(source, action, window, cx),
            PageKey::Edit(thread, pressed) => {
                let shell = cx.entity();
                window.defer(cx, move |window, cx| {
                    let its = shell.read(cx);
                    if its.at == At::Thread(thread)
                        && its.composer.is_focused(window, cx)
                        && !its.covers_pages(source, cx)
                    {
                        if matches!(pressed.key.as_str(), "enter" | "tab") {
                            window.dispatch_event(
                                PlatformInput::KeyDown(KeyDownEvent {
                                    keystroke: pressed,
                                    is_held: false,
                                    prefer_character_input: false,
                                }),
                                cx,
                            );
                        } else {
                            window.dispatch_keystroke(pressed, cx);
                        }
                    }
                });
            }
        }
        cx.notify();
    }

    fn escape_from_extension(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.let_go_of_page(cx);
    }

    pub fn run_shortcut(
        &self,
        source: KeySource,
        action: Box<dyn Action>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let shell = cx.entity();
        window.defer(cx, move |window, cx| {
            let its = shell.read(cx);
            if !its.covers_pages(source, cx) {
                let focus = its.focus.clone();
                focus.dispatch_action(&*action, window, cx);
            }
        });
    }
}
