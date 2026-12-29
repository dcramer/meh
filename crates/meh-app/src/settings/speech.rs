use crate::{
    Talk, keys,
    overlays::{Kind, Line},
    rows::Row,
    shell::Shell,
    speech::Download,
    ui::{self, Weight, sentence},
};
use gpui_kit::*;
use meh_client::{formatting, speech::Listener};

fn name(choice: Option<Listener>) -> &'static str {
    choice.map_or("Off", Listener::name)
}

impl Shell {
    pub fn speech_row(&self, cx: &mut Context<Self>) -> Option<Row> {
        let speech = self.speech(cx);
        if !speech.read(cx).is_here() {
            return None;
        }
        let now = self.hub.read(cx).prefs.speech;
        let row = Row::new("Speech to text");
        let row = match (speech.read(cx).download(), now) {
            (_, None) => row.detail("Runs on this computer."),
            (Some(Download::Getting { percent, .. }), Some(_)) => {
                row.detail(format!("Downloading, {percent}%"))
            }
            (Some(Download::Failed(why)), Some(_)) => {
                let again = ui::button("get-speech", "Try again", Weight::Plain, cx)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.choose_listener(now, cx)));
                row.detail(sentence(why)).refused(true).control(again)
            }
            (None, Some(_)) => row.detail(format!("Hold {} to talk.", keys::that(&Talk))),
        };
        let words = name(now);
        let pick = ui::select("speech", None, words, &self.spots, cx)
            .aria_label(format!("Speech to text: {words}"))
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.show_list(Kind::Listeners, window, cx);
            }));
        Some(row.control(pick))
    }

    pub fn listener_lines(&self, cx: &App) -> Vec<Line> {
        let now = self.hub.read(cx).prefs.speech;
        let speech = self.speech(cx);
        let choices = [None].into_iter().chain(Listener::ON_A_COMPUTER.map(Some));
        let line = |choice: Option<Listener>| {
            let to_get = choice.filter(|listener| !speech.read(cx).has(*listener));
            Line {
                detail: choice.map_or("", Listener::about).to_owned(),
                right: to_get.map_or_else(String::new, |it| formatting::bytes(it.bytes())),
                on: choice == now,
                ..Line::new(name(choice), move |shell, _, cx| {
                    shell.choose_listener(choice, cx);
                })
            }
        };
        choices.map(line).collect()
    }

    fn choose_listener(&mut self, choice: Option<Listener>, cx: &mut Context<Self>) {
        let speech = self.speech(cx);
        speech.update(cx, |speech, cx| speech.choose(choice, cx));
    }
}
