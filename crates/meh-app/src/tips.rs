use crate::{
    Jump, NextWaiting, ToggleTerminal, keys,
    motion::{self, News, USUAL},
    theme::{MONO, SANS, look},
    ui,
};
use gpui_kit::*;
use std::time::Duration;

const LONG_ENOUGH_TO_READ: Duration = Duration::from_secs(15);

const TIPS: &[&str] = &[
    "Ask an agent to start a thread on another device. It knows which ones you have.",
    "Tag a device `fast` on its page in Settings. Then you and your agents can start threads on `fast`.",
    "Ask Claude to have Codex review its work. Agents can start threads with each other.",
    "With Tailscale on your devices, you can reach them from anywhere. Nothing is open to the internet.",
    "Bug only on a Mac? Have the agent start a thread on `mac`. Devices are tagged by system already.",
    "Each thread has a `$PORT` of its own. Use it for your dev server, and nobody fights over 3000.",
    "Got an old Linux box? If you can SSH to it, it can run threads. Add it in Settings > Devices.",
    "Not sure how to build it? Ask for three threads that each try a way, and keep the best one.",
    "Need a GPU? Say so. An agent can start a thread on any device that's tagged `gpu`.",
    "Turn on auto-fix in Settings > Extensions > GitHub, and agents fix failed checks by themselves.",
    "Run threads on a device that stays on, and you can close your laptop. They won't notice.",
    "A thread can wait for another one. Tell it what to do once that's finished.",
    "Don't mind where it runs? Choose Anywhere instead of a device, and meh picks a free one.",
    "Add an MCP server in Settings > Connectors, and every agent on every device can use it.",
    "Add a repository in Settings > Skills, and every agent on every device has the skills you pick.",
    "Type `$` or `/` to pick a skill by name. It works the same with every agent.",
    "{terminal} opens a terminal in the thread's folder, even on another device.",
    "Ask an agent to check again in an hour. It sleeps until then, so the wait costs nothing.",
    "Ask for the tests on `linux` and `mac`. An agent can start a thread on each, side by side.",
    "Put your work account in a group, and your side projects can't use it up.",
    "A dev server on another device still opens right here. Ask the agent for a preview.",
    "Big job? Ask the agent to split it up. It can have several threads going at once.",
    "Add a project once. Any device can work on it, and clones it the first time it has to.",
    "Out of usage? Send it anyway. It gets going when your limit resets.",
    "Commits from a thread on another device come back as a branch, ready for the agent to merge.",
    "{next} takes you to the next thread that needs you, then to what you haven't read.",
    "Your gateway should be the device that never sleeps. Move it in Settings > Devices.",
    "Agents can read a project's other threads. Ask one to pick up where another left off.",
    "Put a device in a group, such as Work, and only that group's projects run on it.",
    "A project can copy your `.env` and run `npm ci` in every new worktree. See Settings > Projects.",
    "A terminal is the same on every device. Start something at your desk, watch it on the couch.",
    "Got two Claude accounts? Make each a profile, and start with whichever has room left.",
    "Want a device left alone? Turn off Run threads on its page, and no agent starts there.",
    "Ask for a chart, a table or a mock-up. Agents can show you things, not just tell you.",
    "Merged threads put themselves away. Pin the ones you want to keep around.",
    "Agents here don't ask for permission. Want to approve something first? Say so in your message.",
    "{jump} finds what was said, too. Add `in:` a project or `file:` a path to narrow it down.",
    "Archived isn't gone. Send a thread a message and it's back, worktree and all.",
];

struct Part {
    words: String,
    is_code: bool,
}

fn parts(tip: &str) -> Vec<Part> {
    let (next, terminal) = (keys::that(&NextWaiting), keys::that(&ToggleTerminal));
    let jump = keys::that(&Jump);
    let parts = tip.split('`').enumerate().map(|(at, words)| Part {
        words: words
            .replace("{next}", &next)
            .replace("{jump}", &jump)
            .replace("{terminal}", &terminal),
        is_code: at % 2 == 1,
    });
    parts.filter(|part| !part.words.is_empty()).collect()
}

fn written(parts: &[Part]) -> String {
    parts.iter().map(|part| part.words.as_str()).collect()
}

pub struct Tips {
    at: usize,
    news: News,
    turning: Task<()>,
}

impl Tips {
    pub fn new() -> Self {
        Self {
            at: meh_client::now_ms() as usize % TIPS.len(),
            news: News::default(),
            turning: Task::ready(()),
        }
    }

    pub fn show(&mut self, cx: &mut Context<Self>) {
        self.news = News::default();
        self.turn(cx);
        self.stay(cx);
    }

    pub fn stay(&mut self, cx: &mut Context<Self>) {
        self.turning = cx.spawn(async |tips, cx| {
            loop {
                cx.background_executor().timer(LONG_ENOUGH_TO_READ).await;
                let turned = tips.update(cx, |tips, cx| {
                    if !cx.reduce_motion() {
                        tips.turn(cx);
                    }
                });
                if turned.is_err() {
                    return;
                }
            }
        });
    }

    pub fn hide(&mut self) {
        self.turning = Task::ready(());
    }

    fn turn(&mut self, cx: &mut Context<Self>) {
        self.at = (self.at + 1) % TIPS.len();
        cx.notify();
    }
}

impl Render for Tips {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colour = look(cx).faint;
        let parts = parts(TIPS[self.at]);
        let runs = parts.iter().map(|part| TextRun {
            len: part.words.len(),
            font: font(if part.is_code { MONO } else { SANS }),
            color: colour.into(),
            background_color: None,
            underline: None,
            strikethrough: None,
        });
        let tip = div()
            .text_size(ui::text::NOTE)
            .line_height(px(18.))
            .child(StyledText::new(written(&parts)).with_runs(runs.collect()));
        match self.news.of("tip", self.at, USUAL, cx) {
            Some(news) => motion::arrive(tip, news, USUAL, cx),
            None => tip.into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeSet, prelude::v1::test};

    #[test]
    fn every_tip_keeps_the_voice() {
        for tip in TIPS.iter().map(|tip| written(&parts(tip))) {
            assert!(tip.ends_with('.'), "a sentence: {tip}");
            assert!(tip.chars().count() <= 100, "fits on a line: {tip}");
            assert!(!tip.contains(['!', '…', '·', '—']), "calm: {tip}");
            assert!(!tip.contains(['{', '}']), "every key is known: {tip}");
            assert!(!tip.contains("Meh"), "the name is lowercase: {tip}");
        }
    }

    #[test]
    fn none_is_there_twice() {
        assert_eq!(TIPS.iter().collect::<BTreeSet<_>>().len(), TIPS.len());
    }

    #[test]
    fn code_is_told_apart_from_a_key_that_looks_like_its_mark() {
        let all = parts("{terminal} on `gpu`.");
        assert_eq!(written(&all), format!("{} on gpu.", keys::shown("ctrl-`")));
        let code: Vec<_> = all.iter().filter(|part| part.is_code).collect();
        assert_eq!(code.len(), 1);
        assert_eq!(code[0].words, "gpu");
    }
}
