use crate::{names, rows::Row, shell::Shell};
use gpui_kit::*;
use meh_client::size_field::{Size, SizeField};

const FIELD: Pixels = px(110.);
const NOTE: Pixels = px(130.);
const NOTE_LINE: Pixels = px(18.);

pub struct SizeRow {
    pub id: &'static str,
    pub name: &'static str,
    pub detail: String,
    pub field: SizeField,
    pub now: Size,
}

impl Shell {
    pub fn size_row(
        &mut self,
        row: SizeRow,
        save: impl Fn(&mut Self, Size, &mut Window, &mut Context<Self>) -> Result<Saves, String>
        + Clone
        + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (id, field, handle) = (row.id, row.field, window.window_handle());
        let read = move |_: &mut Self, typed: String, cx: &mut Context<Self>| {
            let (shell, save) = (cx.entity(), save.clone());
            cx.defer(move |cx| {
                let saved = handle.update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        let size = field.read(&typed);
                        let saved = size.and_then(|size| save(shell, size, window, cx));
                        match saved {
                            Ok(saves) => shell.fields.shows_whats_shared(id, saves),
                            Err(why) => drop(shell.fields.refused_sizes.insert(id, (typed, why))),
                        }
                        cx.notify();
                    });
                });
                if let Err(error) = saved {
                    meh_telemetry::report!(error, "couldn't save a size");
                }
            });
        };
        let placeholder = field.usual.words();
        let input = self.saved_field(id, &row.now.words(), placeholder, read, window, cx);
        let refused = self.fields.why_refused(id);
        let note = match refused {
            Some(_) => None,
            None => self.field_note(id, window, cx),
        };
        let note = div()
            .flex_none()
            .w(NOTE)
            .h(NOTE_LINE)
            .flex()
            .items_center()
            .justify_end()
            .children(note);
        let input = names::field(row.name, input.aria_label(row.name)).w(FIELD);
        let both = div()
            .ml_auto()
            .max_w_full()
            .flex()
            .flex_wrap_reverse()
            .items_center()
            .justify_end()
            .gap_x(px(8.))
            .gap_y(px(2.))
            .child(note)
            .child(input);
        Row::new(row.name)
            .refused(refused.is_some())
            .detail(refused.unwrap_or(row.detail))
            .show(both)
            .render(cx)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Saves {
    Now,
    OnceAgreed,
}
