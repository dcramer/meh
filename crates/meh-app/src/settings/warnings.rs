use crate::{shell::Shell, theme::look, ui, ui_inspector::Named as _};
use gpui_kit::*;
use meh_client::theme::Colours;
use meh_link::system_load::ResourcePressure;
use std::cmp::Reverse;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tone {
    Note,
    Short,
    NeedsYou,
    Failed,
}

impl Tone {
    pub(crate) fn colour(self, look: &Colours<Rgba>) -> Rgba {
        match self {
            Self::Note => look.faint,
            Self::Short => look.text,
            Self::NeedsYou => look.needs_you,
            Self::Failed => look.failed,
        }
    }
}

#[derive(Default)]
pub struct Warnings(Vec<(Tone, String)>);

impl Warnings {
    pub fn add(&mut self, tone: Tone, words: impl Into<String>) {
        self.0.push((tone, words.into()));
    }

    pub fn add_shortages(&mut self, short_of: &[ResourcePressure]) {
        for what in short_of {
            let tone = match what {
                ResourcePressure::Disk => Tone::NeedsYou,
                ResourcePressure::Memory | ResourcePressure::Cpu => Tone::Short,
            };
            self.add(tone, what.words());
        }
    }

    pub fn add_all_of(&mut self, name: &str, others: Self) {
        for (tone, words) in others.0 {
            self.add(tone, format!("{name}: {words}"));
        }
    }

    pub(crate) fn significant(mut self) -> Option<(Tone, Vec<String>)> {
        self.0.retain(|(tone, _)| *tone >= Tone::Short);
        self.worst_first()
    }

    fn worst_first(mut self) -> Option<(Tone, Vec<String>)> {
        self.0.sort_by_key(|(tone, _)| Reverse(*tone));
        let worst = self.0.first()?.0;
        Some((worst, self.0.into_iter().map(|(_, words)| words).collect()))
    }
}

impl Shell {
    pub(super) fn warning(&self, of: &str, warnings: Warnings, cx: &App) -> Option<Stateful<Div>> {
        let look = look(cx);
        let (tone, lines) = warnings.worst_first()?;
        let sentences: Vec<_> = lines.iter().map(|it| it.trim_end_matches('.')).collect();
        let colour = tone.colour(&look);
        let warning = div()
            .id(SharedString::from(format!("warning-{of}")))
            .role(Role::Image)
            .named(sentences.join(". "))
            .flex_none()
            .tooltip(ui::tip(lines.join("\n"), &self.holes))
            .child(ui::icon(meh_client::icons::WARNING).text_color(colour));
        Some(warning)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn a_warning_looks_like_the_worst_of_them_and_names_that_first() {
        assert!(Warnings::default().worst_first().is_none());
        let short_of = [ResourcePressure::Disk, ResourcePressure::Memory];
        let mut warnings = Warnings::default();
        warnings.add(Tone::Note, "No autostart");
        warnings.add_shortages(&short_of);
        let (tone, lines) = warnings.worst_first().unwrap();
        assert_eq!(tone, Tone::NeedsYou);
        assert_eq!(lines, ["Low disk", "Low memory", "No autostart"]);

        let mut significant = Warnings::default();
        significant.add(Tone::Note, "No autostart");
        assert!(significant.significant().is_none());

        let mut mixed = Warnings::default();
        mixed.add(Tone::Note, "No autostart");
        mixed.add_shortages(&short_of);
        let (tone, lines) = mixed.significant().unwrap();
        assert_eq!(tone, Tone::NeedsYou);
        assert_eq!(lines, ["Low disk", "Low memory"]);

        let mut pc = Warnings::default();
        let mut its = Warnings::default();
        its.add(Tone::Failed, "Its folder is gone");
        pc.add_shortages(&short_of);
        pc.add_all_of("Ubuntu", its);
        let (tone, lines) = pc.worst_first().unwrap();
        assert_eq!(tone, Tone::Failed);
        assert_eq!(lines[0], "Ubuntu: Its folder is gone");
    }
}
