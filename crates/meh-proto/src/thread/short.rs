use super::Summary;

const LONGEST_TITLE: usize = 1024;
const LONGEST_TEXT: usize = 4 * 1024;
const MOST: usize = 100;

fn shorten(text: &mut String, longest: usize) {
    if text.len() > longest {
        text.truncate(text.floor_char_boundary(longest));
        text.push('…');
    }
}

impl Summary {
    pub fn in_short(mut self) -> Self {
        shorten(&mut self.title, LONGEST_TITLE);
        shorten(&mut self.asked, LONGEST_TEXT);
        let texts = [
            &mut self.said,
            &mut self.step,
            &mut self.sign_in,
            &mut self.unread_because,
        ];
        for text in texts.into_iter().flatten() {
            shorten(text, LONGEST_TEXT);
        }
        if let Some(secret) = &mut self.secret {
            shorten(&mut secret.why, LONGEST_TEXT);
        }
        self.choices.truncate(MOST);
        for choice in &mut self.choices {
            shorten(choice, LONGEST_TEXT);
        }
        self.waits.truncate(MOST);
        for wait in &mut self.waits {
            shorten(&mut wait.text, LONGEST_TEXT);
        }
        self.wake_ups.truncate(MOST);
        for wake_up in &mut self.wake_ups {
            shorten(&mut wake_up.text, LONGEST_TEXT);
        }
        self.background.truncate(MOST);
        for task in &mut self.background {
            shorten(&mut task.subject, LONGEST_TEXT);
        }
        let older = self.other_prs.len().saturating_sub(MOST);
        self.other_prs.drain(..older);
        for pr in self.pr.iter_mut().chain(&mut self.other_prs) {
            shorten(&mut pr.title, LONGEST_TITLE);
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::event::{BackgroundTask, WakeUp};

    fn long(of: &str) -> String {
        of.repeat(1024 * 1024)
    }

    fn summary() -> Summary {
        serde_json::from_value(serde_json::json!({
            "seq": 1,
            "title": "Fix race",
            "profile": crate::id::ProfileId::made_at(1),
            "choice": {"model": "m", "effort": null},
            "parent": null,
            "running": false,
            "question": null,
            "waiting_since_ms": null,
            "paused_until_ms": null,
            "auto_resume": false,
            "failed": false,
            "pr": null,
            "usage": crate::event::Usage::default(),
            "last_active_ms": 1,
        }))
        .unwrap()
    }

    #[test]
    fn a_thread_that_says_far_too_much_stays_small_in_the_list() {
        let task = BackgroundTask {
            id: "a".into(),
            subject: long("b"),
            since_ms: None,
            is_left: false,
            helper: None,
        };
        let wake_up = WakeUp {
            id: "a".into(),
            text: long("c"),
            at_ms: None,
        };
        let its = Summary {
            title: long("é"),
            asked: long("a"),
            choices: vec![long("a"); 200],
            said: Some(long("ä")),
            step: Some(long("a")),
            background: vec![task; 200],
            wake_ups: vec![wake_up; 200],
            ..summary()
        };
        let its = its.in_short();
        let size = serde_json::to_string(&its).unwrap().len();
        assert!(size < 2 * 1024 * 1024, "{size}");
        assert!(its.title.ends_with("é…"));
        assert_eq!(its.clone().in_short().background.len(), MOST);
    }

    #[test]
    fn a_usual_thread_stays_as_it_is() {
        let its = summary();
        assert_eq!(its.clone().in_short(), its);
    }
}
