use crate::{
    shell::{At, Shell},
    ui::{
        self, Weight,
        rows::{Head, Row, group, panel},
        sentence,
    },
    ui_inspector,
};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use meh_link::{
    api::settings::Change,
    shared::{setting::CantSet, vocabulary::VocabularyEntry},
};

const NAME: &str = "Names and words";
const FIELD: &str = "A name or word you use";

#[derive(Default)]
pub struct Adds {
    field: Option<Entity<InputState>>,
    trouble: Option<String>,
}

impl Adds {
    pub(super) fn is_focused(&self, window: &Window, cx: &App) -> bool {
        self.field
            .as_ref()
            .is_some_and(|field| field.read(cx).focus_handle(cx).is_focused(window))
    }
}

impl Shell {
    pub fn words_row(&self, cx: &mut Context<Self>) -> Row {
        let has = match self.hub.read(cx).index.state.words.len() {
            0 => String::new(),
            has => has.to_string(),
        };
        Row::new(NAME)
            .detail("What speech to text should get right, on all your devices.")
            .state(has, cx)
            .opens(
                "words",
                cx.listener(|shell, _, window, cx| shell.go(At::Words, window, cx)),
            )
            .plain()
    }

    pub fn render_words(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let can_manage = self.hub.read(cx).may(meh_link::api::Scope::Manage);
        let words = self.hub.read(cx).index.state.words.clone();
        let mut words: Vec<_> = words.into_iter().collect();
        words.sort_by_key(|(word, _)| word.to_lowercase());
        let head = Head::new(NAME)
            .below(At::Words, &cx.weak_entity(), cx)
            .about(ui::quiet(
                "Speech to text writes these when it hears something like them, on all your devices.",
                cx,
            ))
            .render();
        let adds = can_manage.then(|| self.render_add_word(window, cx));
        let words = words.iter().map(|(word, of)| self.word_row(word, of, cx));
        let rows: Vec<_> = adds.into_iter().chain(words).collect();
        let body = if rows.is_empty() {
            ui::quiet("No words added yet.", cx).into_any_element()
        } else {
            group(rows)
        };
        vec![head, body]
    }

    fn render_add_word(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let field = match &self.fields.adds_word.field {
            Some(field) => field.clone(),
            None => {
                let field = cx.new(|cx| InputState::new(window, cx).placeholder(FIELD));
                cx.subscribe_in(&field, window, |shell, _, event, window, cx| match event {
                    InputEvent::PressEnter { .. } => shell.add_word(window, cx),
                    InputEvent::Change => {
                        shell.fields.adds_word.trouble = None;
                        cx.notify();
                    }
                    _ => {}
                })
                .detach();
                self.fields.adds_word.field = Some(field.clone());
                field
            }
        };
        let trouble = self.fields.adds_word.trouble.as_deref();
        let trouble = trouble.map(|why| ui::trouble_line(why, cx));
        let input = ui_inspector::field(FIELD, ui::input(&field).aria_label(FIELD));
        let add = ui::button("add-word", "Add", Weight::Plain, cx)
            .on_click(cx.listener(|shell, _, window, cx| shell.add_word(window, cx)));
        let line = div().flex().items_center().gap(px(8.));
        let line = line.child(input.flex_1().min_w_0()).child(add);
        let both = div().w_full().flex().flex_col().gap(px(8.));
        panel()
            .id("adds-word")
            .child(both.child(line).children(trouble))
    }

    fn add_word(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.fields.adds_word.field.clone() else {
            return;
        };
        let word = field.read(cx).value().trim().to_owned();
        if word.is_empty() {
            return field.update(cx, |field, cx| field.focus(window, cx));
        }
        match self.changes_words(Change::Word { word, on: true }, cx) {
            Ok(()) => field.update(cx, |field, cx| {
                field.set_value("", window, cx);
                field.focus(window, cx);
            }),
            Err(why) => self.fields.adds_word.trouble = Some(why),
        }
        cx.notify();
    }

    fn changes_words(&self, change: Change, cx: &mut Context<Self>) -> Result<(), String> {
        let mut state = self.hub.read(cx).index.state.clone();
        let refused = |error: CantSet| sentence(&error.to_string());
        state.show(&change, meh_client::now_ms()).map_err(refused)?;
        self.change(change, cx);
        Ok(())
    }

    fn word_row(&self, word: &str, of: &VocabularyEntry, cx: &mut Context<Self>) -> Stateful<Div> {
        let can_manage = self.hub.read(cx).may(meh_link::api::Scope::Manage);
        let own = of.heard_as.iter().enumerate().map(|(n, heard)| {
            let tag = ui::tag(heard.clone(), true, cx);
            if !can_manage {
                return tag;
            }
            let id = SharedString::from(format!("stop-replacing-{word}-{n}"));
            let label = format!("Stop replacing {heard} with {word}");
            let change = Change::HeardAs {
                word: word.to_owned(),
                heard: heard.clone(),
                on: false,
            };
            let off = ui::tag_off(id, label, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.change(change.clone(), cx)));
            tag.pr(px(3.)).child(off)
        });
        let title = format!("What does speech to text write instead of {word}?");
        let of_word = word.to_owned();
        let add = can_manage.then(|| {
            ui::add_tag(
                SharedString::from(format!("replace-{word}")),
                format!("Add replacement for {word}"),
                cx,
            )
            .on_click(cx.listener(move |shell, _, window, cx| {
                let word = of_word.clone();
                let run = move |shell: &mut Self, heard, _: &mut Window, cx: &mut Context<Self>| {
                    let word = word.clone();
                    shell.changes_words(
                        Change::HeardAs {
                            word,
                            heard,
                            on: true,
                        },
                        cx,
                    )
                };
                shell.ask_for(title.clone(), "", "Replace", run, window, cx);
            }))
        });
        let replaces = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .child(ui::quiet("Replaces", cx).mr(px(4.)))
            .children(own)
            .children(add);
        let label = format!("Remove {word}");
        let change = Change::Word {
            word: word.to_owned(),
            on: false,
        };
        let id = SharedString::from(format!("remove-{word}"));
        let remove = can_manage.then(|| {
            ui::icon_button(id, "x", label, &self.holes, cx)
                .on_click(cx.listener(move |shell, _, _, cx| shell.change(change.clone(), cx)))
        });
        let row = Row::new(word.to_owned())
            .a_thing()
            .below([replaces.into_any_element()]);
        match remove {
            Some(remove) => row.control(remove).render(cx),
            None => row.render(cx),
        }
    }
}
