use crate::{
    over::{Line, below},
    rows::Row,
    shell::Shell,
    ui,
};
use gpui_kit::*;
use meh_link::{
    api::settings::Change,
    load::{turns, usual_turns},
    shared::Device,
};
use meh_proto::id::DeviceId;

const CHOICES: [u32; 6] = [1, 2, 4, 8, 16, 32];

fn automatic(cores: Option<u32>) -> String {
    match cores {
        Some(cores) => format!("Automatic ({})", usual_turns(cores)),
        None => "Automatic".to_owned(),
    }
}

fn choices(now: Option<u32>) -> Vec<u32> {
    let mut choices: Vec<_> = CHOICES.into_iter().chain(now).collect();
    choices.sort_unstable();
    choices.dedup();
    choices
}

impl Shell {
    pub(super) fn agent_limit_row(
        &self,
        id: DeviceId,
        device: &Device,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let now = device.most_turns;
        let words = now.map_or_else(|| automatic(self.cores_of(id, cx)), |now| now.to_string());
        let pick = ui::select("agent-limit", None, words.clone(), &self.spots, cx)
            .aria_label(format!("Agent limit: {words}"))
            .on_click(cx.listener(move |shell, _, window, cx| {
                let at = shell.spots.menu("agent-limit");
                let lines = shell.agent_limit_lines(id, now, cx);
                shell.show_menu_of("agent-limit", at, lines, window, cx);
            }));
        Row::new("Agent limit")
            .detail("How many run at once. Others wait their turn.")
            .control(pick)
            .render(cx)
    }

    fn cores_of(&self, id: DeviceId, cx: &App) -> Option<u32> {
        let load = self.hub.read(cx).index.loads.get(&id);
        load.map(|load| load.cores)
    }

    fn agent_limit_lines(&self, id: DeviceId, now: Option<u32>, cx: &App) -> Vec<Line> {
        let line = |words: String, most: Option<u32>| Line {
            on: now == most,
            ..Line::new(words, move |shell, _, cx| {
                shell.change(Change::DeviceTurns { device: id, most }, cx)
            })
        };
        let mut lines = vec![line(automatic(self.cores_of(id, cx)), None)];
        let numbers = choices(now).into_iter();
        lines.extend(numbers.map(|most| line(most.to_string(), Some(most))));
        let other = Line::new("Another number…", move |shell, window, cx| {
            shell.ask_for(
                "How many agents can run at once?",
                &now.map(|now| now.to_string()).unwrap_or_default(),
                "Save",
                move |shell, typed, _, cx| {
                    let most = Some(turns(&typed)?);
                    shell.change(Change::DeviceTurns { device: id, most }, cx);
                    Ok::<_, String>(())
                },
                window,
                cx,
            );
        });
        below(lines, [other])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_number_of_your_own_is_listed_with_the_others() {
        assert_eq!(choices(None), CHOICES);
        assert_eq!(choices(Some(8)), CHOICES);
        assert_eq!(choices(Some(6)), [1, 2, 4, 6, 8, 16, 32]);
        assert_eq!(automatic(Some(64)), "Automatic (16)");
    }
}
