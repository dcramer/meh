use super::{Side, surface::Clicked};
use crate::shell::{At, Shell};
use gpui_kit::*;
use meh_client::{
    acts::{Ended, NotDone},
    drafts::Posted,
    query::Fresh,
    views::Clicks,
};
use meh_link::api::views::{self, ClickInPanel, Did, LookAtPanel};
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
    pub(super) fn is_clicking_beside(&self, cx: &App) -> bool {
        let (thread, panel) = (self.side.thread, self.side.tool());
        let is_it = |its: &Clicks<ClickInPanel>| {
            Some(its.asked.thread) == thread && Some(&its.asked.panel) == panel.as_ref()
        };
        self.is_doing(is_it, cx)
    }

    fn is_beside(&self, thread: ThreadId, panel: &str) -> bool {
        let is_it = self.side.thread == Some(thread) && self.is_side_open();
        is_it && self.side.tool().as_deref() == Some(panel)
    }

    pub(super) fn click_beside(
        &mut self,
        action: Value,
        said: Option<Posted>,
        clicked: &Clicked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(thread), Some(panel)) = (self.side.thread, self.side.tool()) else {
            return;
        };
        let Some(clicked) = clicked.clone() else {
            return;
        };
        let seen = LookAtPanel {
            thread,
            panel: panel.clone(),
            at: clicked.at,
            has: None,
        };
        let clicks = Clicks::in_panel(seen, clicked.from, action).saying(said);
        self.does_then(clicks, window, cx, move |shell, ended, window, cx| {
            let has_come = matches!(&ended, Some(Ok(clicked)) if clicked.now.is_some());
            if let Some(look) = shell.side.look.as_ref().filter(|_| !has_come)
                && shell.is_beside(thread, &panel)
            {
                look.asks_again();
            }
            shell.shows_what_it_did(thread, ended, window, cx)
        });
        cx.notify();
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
            has: None,
        };
        let clicks = Clicks::in_panel(seen, String::new(), action);
        self.does_then(clicks, window, cx, move |shell, ended, window, cx| {
            if shell.side.thread == Some(thread) {
                let is_done = matches!(ended, Some(Ok(_))) && shell.is_side_open();
                shell.side.doing.take_if(|_| !is_done);
                shell.side.doing.iter_mut().for_each(|it| it.is_done = true);
                shell.side.panels.asks_again();
            }
            shell.shows_what_it_did(thread, ended, window, cx)
        });
        cx.notify();
    }

    fn shows_what_it_did(
        &mut self,
        thread: ThreadId,
        ended: Option<Ended<views::Clicked>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), NotDone> {
        let Some(clicked) = ended.transpose()? else {
            return Ok(());
        };
        if let Did::Done {
            thread: started,
            says,
            ..
        } = &clicked.did
        {
            if let Some(says) = says {
                self.done_unseen(says.clone(), cx);
            }
            if let Some(started) = started.filter(|_| self.at == At::Thread(thread)) {
                self.go(At::Thread(started), window, cx);
            }
        }
        Ok(())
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
