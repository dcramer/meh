use crate::{
    Talk, keys,
    rows::{Row, segment, segments},
    shell::Shell,
    speech::Download,
    ui::{self, Weight, sentence},
};
use gpui_kit::*;
use meh_client::{speech::Listener, words};

impl Shell {
    pub fn speech_row(&self, cx: &mut Context<Self>) -> Option<Row> {
        let speech = self.speech(cx);
        if !speech.read(cx).is_here() {
            return None;
        }
        let now = self.hub.read(cx).prefs.speech;
        let row = Row::new("Speech to text");
        let row = match (speech.read(cx).download(), now) {
            (_, None) => {
                let size = words::bytes(Listener::ParakeetUltra.bytes());
                row.detail(format!(
                    "Runs on this computer, after a download of {size}."
                ))
            }
            (Some(Download::Getting { percent, .. }), Some(listener)) => {
                let size = words::bytes(listener.bytes());
                row.detail(format!("Downloading {size}: {percent}%"))
            }
            (Some(Download::Failed(why)), Some(_)) => {
                let again = ui::button("get-speech", "Try again", Weight::Plain, cx)
                    .on_click(cx.listener(move |shell, _, _, cx| shell.choose_listener(now, cx)));
                row.detail(sentence(why)).refused(true).control(again)
            }
            (None, Some(listener)) => {
                let key = keys::that(&Talk);
                row.detail(format!("{} Hold {key} to talk.", listener.about()))
            }
        };
        let choices = [None].into_iter().chain(Listener::ALL.map(Some));
        let choices = choices.enumerate().map(|(nth, choice)| {
            let name = choice.map_or("Off", Listener::name);
            segment(("speech", nth), name, now == choice, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.choose_listener(choice, cx)))
        });
        let choices: Vec<_> = choices.collect();
        Some(row.control(segments(choices, cx)))
    }

    fn choose_listener(&mut self, choice: Option<Listener>, cx: &mut Context<Self>) {
        let speech = self.speech(cx);
        speech.update(cx, |speech, cx| speech.choose(choice, cx));
    }
}
