use super::Side;
use crate::{
    cards::ArtifactExtensionAction,
    html_page::Frame,
    shell::{At, Shell},
};
use gpui_kit::*;
use meh_client::{
    actions::{Ended, NotDone},
    cards::CardId,
    drafts::Posted,
    html_page::RequestRef,
    query::Fresh,
    tabs::Key,
    views::Clicks,
};
use meh_link::api::views::{self, Did, LookAtArtifact, LookAtPanel};
use meh_proto::{
    id::ThreadId,
    ui::{Button, Does},
};
use serde_json::Value;

pub(super) struct Doing {
    pub button: Button,
    is_done: bool,
}

impl Side {
    pub(super) fn does(&self, is_it: impl Fn(&Button) -> bool) -> bool {
        self.doing
            .as_ref()
            .is_some_and(|doing| is_it(&doing.button))
    }

    pub(super) fn has_seen_what_it_did(&mut self, panels: &Fresh) {
        let is_seen = !matches!(panels, Fresh::Coming);
        self.doing.take_if(|doing| doing.is_done && is_seen);
    }
}

impl Shell {
    #[expect(clippy::too_many_arguments, reason = "panel action dispatch")]
    pub(crate) fn run_panel_action(
        &mut self,
        thread: ThreadId,
        panel: String,
        at: Option<Value>,
        from: String,
        action: Value,
        said: Option<Posted>,
        html_reply: Option<(WeakEntity<Frame>, RequestRef, bool)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let seen = LookAtPanel {
            thread,
            panel: panel.clone(),
            at,
            page_hash: None,
            supports_prompt: false,
            supports_copy: false,
        };
        let mut clicks = Clicks::in_panel(seen, from, action).saying(said);
        if let Some((frame, request, user_activation)) = html_reply {
            clicks = clicks.activated(user_activation);
            let told = clicks.told();
            self.does_then(clicks, window, cx, move |shell, ended, window, cx| {
                let is_told = frame
                    .update(cx, |frame, _| {
                        frame.finish_action(request, &told, ended.as_ref())
                    })
                    .unwrap_or(false);
                shell.looks_again_after(thread, &panel, ended.as_ref(), window, cx);
                match told.get().filter(|_| is_told) {
                    Some(did) => shell.goes_to_what_started(thread, did, window, cx),
                    None if is_told => {}
                    None => return shell.shows_what_it_did(thread, ended, window, cx),
                }
                Ok(())
            });
        } else {
            self.does_then(clicks, window, cx, move |shell, ended, window, cx| {
                shell.looks_again_after(thread, &panel, ended.as_ref(), window, cx);
                shell.shows_what_it_did(thread, ended, window, cx)
            });
        }
        cx.notify();
    }

    fn looks_again_after(
        &mut self,
        thread: ThreadId,
        panel: &str,
        ended: Option<&Ended<views::Clicked>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let has_come = matches!(ended, Some(Ok(clicked)) if clicked.now.is_some());
        if has_come {
            return;
        }
        let id = CardId::new(thread, Key::Tool(panel.to_owned()));
        if let Some(card) = self.cards.get_mut(&id) {
            card.reconnected(window, cx);
        }
    }

    pub(super) fn tell_tool(
        &mut self,
        tool: &str,
        button: Button,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(thread), Does::Action(action)) = (self.side.thread, button.does.clone()) else {
            return;
        };
        if self.side.doing.is_some() {
            return;
        }
        let is_done = false;
        self.side.doing = Some(Doing { button, is_done });
        let seen = LookAtPanel {
            thread,
            panel: tool.to_owned(),
            at: None,
            page_hash: None,
            supports_prompt: false,
            supports_copy: false,
        };
        let clicks = Clicks::in_panel(seen, String::new(), action);
        self.does_then(clicks, window, cx, move |shell, ended, window, cx| {
            if shell.side.thread == Some(thread) {
                let is_done = matches!(ended, Some(Ok(_))) && shell.is_overview_open();
                shell.side.doing.take_if(|_| !is_done);
                shell.side.doing.iter_mut().for_each(|it| it.is_done = true);
                shell.side.panels.asks_again();
            }
            shell.shows_what_it_did(thread, ended, window, cx)
        });
        cx.notify();
    }

    pub(super) fn shows_what_it_did(
        &mut self,
        thread: ThreadId,
        ended: Option<Ended<views::Clicked>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), NotDone> {
        let Some(clicked) = ended.transpose()? else {
            return Ok(());
        };
        if let Did::Done { says, copy, .. } = &clicked.did {
            if let Some(text) = copy {
                #[expect(clippy::disallowed_methods, reason = "toast shows it was copied")]
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            }
            if let Some(says) = says {
                self.done_unseen(says.clone(), cx);
            } else if copy.is_some() {
                self.done_unseen("Copied", cx);
            }
        }
        self.goes_to_what_started(thread, &clicked.did, window, cx);
        Ok(())
    }

    pub(crate) fn run_artifact_action(
        &mut self,
        run: &ArtifactExtensionAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let artifact = run.artifact;
        let extension = run.extension.clone();
        let opened = self
            .artifact_extension
            .as_ref()
            .filter(|dialog| dialog.artifact == artifact && dialog.extension == extension)
            .map(|dialog| dialog.opened);
        let seen = LookAtArtifact {
            artifact,
            extension: extension.clone(),
            at: run.at.clone(),
        };
        let clicks = Clicks::in_artifact(seen, run.from.clone(), run.action.clone());
        self.does_then(clicks, window, cx, move |shell, ended, window, cx| {
            let Some(clicked) = ended.transpose()? else {
                return Ok(());
            };
            if let Did::Done {
                says, copy, thread, ..
            } = &clicked.did
            {
                if let Some(text) = copy {
                    #[expect(clippy::disallowed_methods, reason = "toast shows it was copied")]
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                }
                if let Some(says) = says {
                    shell.done_unseen(says.clone(), cx);
                } else if copy.is_some() {
                    shell.done_unseen("Copied", cx);
                }
                if let Some(started) = thread
                    && let Some(opened) = opened
                    && shell
                        .artifact_extension
                        .as_ref()
                        .is_some_and(|dialog| dialog.opened == opened)
                {
                    shell.go(At::Thread(*started), window, cx);
                }
            }
            Ok(())
        });
        cx.notify();
    }

    pub(super) fn goes_to_what_started(
        &mut self,
        from: ThreadId,
        did: &Did,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Did::Done {
            thread: Some(started),
            ..
        } = did
            && self.at == At::Thread(from)
        {
            self.go(At::Thread(*started), window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::prelude::v1::test;

    #[test]
    fn a_button_turns_until_the_tabs_show_what_it_did() {
        let button = Button::new("Stop", json!({"do": "stop"}));
        let is_it = |doing: &Button| doing.label == "Stop";
        let doing = |is_done| Side {
            doing: Some(Doing {
                button: button.clone(),
                is_done,
            }),
            ..Side::default()
        };
        for (is_done, panels, is_over) in [
            (false, Fresh::Now, false),
            (true, Fresh::Coming, false),
            (true, Fresh::Now, true),
            (true, Fresh::Failed("it broke".to_owned()), true),
        ] {
            let mut side = doing(is_done);
            side.has_seen_what_it_did(&panels);
            assert_eq!(side.does(is_it), !is_over, "{is_done} {panels:?}");
        }
    }
}
