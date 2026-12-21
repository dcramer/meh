use crate::{
    look::look,
    rows::{Row, group},
    settings::Page,
    shell::{At, Shell},
    ui::{self, Weight, sentence},
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use meh_client::{connectors, link::Link};
use meh_extensions::{Account, Ask, Extension, OfAccount, SendsTo, Settings};
use meh_link::{
    api::{
        exports::{EndDestination, SendThreadsTo},
        extensions::ReadAccount,
    },
    shared,
};
use meh_proto::{extension::ExtensionId, ui::View};
use serde_json::{Value, json};
use std::{
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};

const IS_SLOW: Duration = Duration::from_millis(400);

#[derive(Clone, PartialEq)]
struct DrawnFor {
    mark: String,
    sign_in: String,
    settings: Settings,
}

#[derive(Clone, PartialEq)]
struct Good {
    view: View,
    at: Option<Value>,
    drawn_for: DrawnFor,
}

#[derive(PartialEq)]
struct Picked {
    key: String,
    value: Option<Value>,
}

#[derive(Clone, Debug, PartialEq)]
struct Trouble {
    why: String,
    at: Option<Value>,
}

type Sent = Option<SendsTo>;

struct Told {
    before: Sent,
    now: Sent,
}

#[derive(Default)]
pub struct ItsView {
    of: Option<ExtensionId>,
    good: Option<Good>,
    trouble: Option<Trouble>,
    looking: Option<Value>,
    drawn_for: Option<DrawnFor>,
    picked: Option<Picked>,
    told: Option<Told>,
    acting: Option<Rc<()>>,
    drawing: Option<Task<()>>,
    slow: Option<Task<()>>,
    is_slow: bool,
}

struct Drawn {
    view: Option<View>,
    row: Option<Stateful<Div>>,
}

impl ItsView {
    pub fn waits(&self) -> bool {
        self.acting.is_some() || self.picked.is_some()
    }

    pub fn is_slow(&self) -> bool {
        self.is_slow
    }

    pub fn picked_in(&self, key: &str) -> Option<Option<&Value>> {
        let picked = self.picked.as_ref().filter(|picked| picked.key == key);
        picked.map(|picked| picked.value.as_ref())
    }

    fn has_ended(&mut self) {
        self.picked = None;
        self.slow = None;
        self.is_slow = false;
    }

    fn sends_to(&self, known: Sent) -> Sent {
        match &self.told {
            Some(told) if told.before == known => told.now.clone(),
            _ => known,
        }
    }

    fn drew(&mut self, drawn: Result<View, String>) {
        self.has_ended();
        self.drawing = None;
        let now = self.drawn_for.clone();
        match (drawn, now) {
            (Ok(view), Some(drawn_for)) => {
                self.trouble = None;
                let at = self.looking.clone();
                self.good = Some(Good {
                    view,
                    at,
                    drawn_for,
                });
            }
            (Err(why), now) => {
                self.good
                    .take_if(|good| Some(&good.drawn_for) != now.as_ref());
                let at = self.looking.clone();
                self.trouble = Some(Trouble { why, at });
                if let Some(good) = &self.good {
                    self.looking = good.at.clone();
                }
            }
            (Ok(_), None) => {}
        }
    }
}

struct Asker {
    link: Link,
    extension: ExtensionId,
    drawn_for: String,
    told: Arc<Mutex<Option<Sent>>>,
}

impl Asker {
    async fn answer(self: Arc<Self>, ask: Ask) -> Result<Value, String> {
        let (extension, drawn_for) = (self.extension, self.drawn_for.clone());
        let done = match ask {
            Ask::Account(OfAccount::Get {
                url,
                most_requests,
                within_ms,
            }) => {
                let asked = ReadAccount {
                    extension,
                    drawn_for,
                    url,
                    most_requests,
                    within_ms,
                };
                self.link.ask(asked).await.map(|answer| json!(answer))
            }
            Ask::Account(OfAccount::SendThreadsTo { to }) => {
                let sent = to.as_ref().map(|to| SendsTo {
                    label: to.label.clone(),
                    value: to.value.clone(),
                });
                let done = match to {
                    Some(to) => {
                        let asked = SendThreadsTo {
                            extension,
                            drawn_for,
                            url: to.url,
                            pointer: to.pointer,
                            label: to.label,
                            value: to.value,
                        };
                        self.link.ask(asked).await
                    }
                    None => {
                        let asked = EndDestination {
                            extension,
                            drawn_for,
                        };
                        self.link.ask(asked).await
                    }
                };
                if done.is_ok() {
                    *self.told.lock().unwrap() = Some(sent);
                }
                done.map(|()| Value::Null)
            }
            Ask::Look(_) | Ask::List(_) | Ask::Say(_) => {
                return Err("settings can't ask for that".to_owned());
            }
        };
        done.map_err(|error| error.to_string())
    }
}

fn known_to_send_to(state: &shared::State, id: ExtensionId) -> Sent {
    let its = state.destinations.get(&id)?;
    Some(SendsTo {
        label: its.label.clone(),
        value: its.value.clone(),
    })
}

impl Shell {
    fn that_draws_settings(&self, id: ExtensionId, cx: &App) -> Option<(Arc<Extension>, DrawnFor)> {
        let its = |it: &Arc<Extension>| it.id == id.as_str() && it.is.settings;
        let it = self.those_on(cx).into_iter().find(its)?;
        let index = &self.hub.read(cx).index;
        let signed_in = connectors::is_signed_in(index, id);
        let sends_to = known_to_send_to(&index.state, id);
        let now = DrawnFor {
            mark: it.mark.clone(),
            sign_in: index.state.drawn_for(id).unwrap_or_default(),
            settings: Settings {
                account: Account { signed_in },
                sends_to: self.fields.its_view.sends_to(sends_to),
            },
        };
        Some((it, now))
    }

    fn has_its_settings_here(&self, cx: &App) -> Option<ExtensionId> {
        match self.at {
            At::ExtensionSettings(id) => Some(id),
            At::Settings(Page::General) => self.picks_where_threads_go(cx),
            _ => None,
        }
    }

    pub fn its_settings_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let its = self.has_its_settings_here(cx);
        let its = its.and_then(|id| Some((id, self.that_draws_settings(id, cx)?.1)));
        let of = its.as_ref().map(|(id, _)| *id);
        if self.fields.its_view.of != of {
            self.fields.in_view.clear();
            self.fields.its_view = ItsView {
                of,
                ..ItsView::default()
            };
        }
        let Some((_, now)) = its else { return };
        let its = &self.fields.its_view;
        if its.acting.is_none() && its.drawn_for.as_ref() != Some(&now) {
            self.draw_its_settings(window, cx);
        }
    }

    fn draw_its_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.has_its_settings_here(cx) else {
            return;
        };
        let (drawn, link) = (self.that_draws_settings(id, cx), self.link(cx));
        let (Some((it, now)), Some(link)) = (drawn, link) else {
            return;
        };
        let its = &mut self.fields.its_view;
        let (settings, at) = (now.settings.clone(), its.looking.clone());
        let asker = Arc::new(Asker {
            link: link.clone(),
            extension: id,
            drawn_for: now.sign_in.clone(),
            told: Arc::default(),
        });
        its.drawn_for = Some(now);
        let drawn = link.run(async move {
            let answers = |ask| asker.clone().answer(ask);
            Ok(it.settings(&settings, at, answers).await)
        });
        its.drawing = Some(cx.spawn_in(window, async move |shell, cx| {
            let drawn = drawn.await;
            let _ = shell.update_in(cx, |shell, _, cx| {
                let drawn = drawn.map_err(|error| shell.hub.read(cx).why(&error));
                shell.fields.its_view.drew(drawn.flatten());
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub fn look_in_its_settings(
        &mut self,
        at: Option<Value>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.fields.in_view.clear();
        self.fields.its_view.looking = at;
        self.draw_its_settings(window, cx);
    }

    pub fn shows_as_picked(&mut self, key: &str, value: Option<Value>, cx: &mut Context<Self>) {
        let its = &mut self.fields.its_view;
        its.has_ended();
        let key = key.to_owned();
        its.picked = Some(Picked { key, value });
        its.slow = Some(cx.spawn(async move |shell, cx| {
            cx.background_executor().timer(IS_SLOW).await;
            let _ = shell.update(cx, |shell, cx| {
                shell.fields.its_view.is_slow = true;
                cx.notify();
            });
        }));
    }

    pub fn act_in_its_settings(
        &mut self,
        action: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let its = self.has_its_settings_here(cx);
        let its = its.and_then(|id| Some((id, self.that_draws_settings(id, cx)?)));
        let (Some((id, (it, now))), Some(link)) = (its, self.link(cx)) else {
            self.fields.its_view.has_ended();
            return;
        };
        let does = action["does"].as_str().unwrap_or_default().to_owned();
        let about = action.get("about").cloned();
        let before = known_to_send_to(&self.hub.read(cx).index.state, id);
        let mine = Rc::new(());
        let its = &mut self.fields.its_view;
        its.acting = Some(mine.clone());
        let told = Arc::<Mutex<Option<Sent>>>::default();
        let asker = Arc::new(Asker {
            link: link.clone(),
            extension: id,
            drawn_for: now.sign_in,
            told: told.clone(),
        });
        let did = link.run(async move {
            let answers = |ask| asker.clone().answer(ask);
            Ok(it
                .click_in_settings(&now.settings, does, about, answers)
                .await)
        });
        self.ask_either(did, window, cx, move |shell, did, window, cx| {
            let its = &mut shell.fields.its_view;
            let is_here = its.acting.take_if(|now| Rc::ptr_eq(now, &mine)).is_some();
            let now = told.lock().unwrap().take().filter(|_| is_here);
            let picked_off = matches!(now, Some(None));
            if let Some(now) = now {
                its.told = Some(Told { before, now });
            }
            let did = did.flatten();
            if is_here {
                if did.is_err() {
                    its.has_ended();
                }
                match did.is_ok() {
                    true => shell.draw_its_settings(window, cx),
                    false => shell.its_settings_changed(window, cx),
                }
            }
            if let Err(why) = did {
                shell.failed("Couldn't do that", &why, cx);
            }
            if picked_off && shell.at == At::Settings(Page::General) {
                shell.sends_nowhere(window, cx);
            }
        });
        cx.notify();
    }

    fn drawn_settings(&self, id: ExtensionId, cx: &mut Context<Self>) -> Option<Drawn> {
        self.that_draws_settings(id, cx)?;
        let its = &self.fields.its_view;
        let view = its.good.as_ref().map(|good| good.view.clone());
        let row = match its.trouble.clone() {
            Some(trouble) => Some(self.couldnt_draw(trouble, view.is_none(), cx)),
            None if view.is_none() => {
                let row = Row::new("Loading").lead(ui::spinner("loading-its-settings", &look(cx)));
                Some(row.render(cx))
            }
            None => None,
        };
        Some(Drawn { view, row })
    }

    pub(super) fn render_its_view(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let Drawn { view, row } = self.drawn_settings(id, cx)?;
        let view = view.map(|view| self.render_view(&view, id.to_string(), window, cx));
        let row = row.map(|row| group([row]));
        let all = div().w_full().flex().flex_col().gap(px(12.));
        Some(all.children(view).children(row).into_any_element())
    }

    pub(in crate::settings) fn its_view_in_rows(
        &mut self,
        id: ExtensionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        let Some(Drawn { view, row }) = self.drawn_settings(id, cx) else {
            return vec![];
        };
        let view = view.map(|view| self.render_view_in_rows(&view, id.to_string(), window, cx));
        view.into_iter().flatten().chain(row).collect()
    }

    fn couldnt_draw(
        &self,
        Trouble { why, at }: Trouble,
        is_all_there_is: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let is_trying = self.fields.its_view.drawing.is_some();
        let back = (is_all_there_is && at.is_some()).then(|| {
            ui::button("draw-first", "Back", Weight::Plain, cx).on_click(
                cx.listener(|shell, _, window, cx| shell.look_in_its_settings(None, window, cx)),
            )
        });
        let again = ui::button("draw-again", "Try again", Weight::Plain, cx)
            .when(is_trying, |button| button.opacity(0.6))
            .on_click(cx.listener(move |shell, _, window, cx| {
                if shell.fields.its_view.drawing.is_none() {
                    shell.look_in_its_settings(at.clone(), window, cx);
                }
            }));
        Row::new("Couldn't load this")
            .detail(sentence(&why))
            .refused(true)
            .show_some(back)
            .control(again)
            .render(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn drawn_for(signed_in: bool) -> DrawnFor {
        DrawnFor {
            mark: String::new(),
            sign_in: String::new(),
            settings: Settings {
                account: Account { signed_in },
                sends_to: None,
            },
        }
    }

    fn text(says: &str) -> View {
        let text = says.to_owned();
        View::Text { text }
    }

    #[test]
    fn an_error_keeps_the_last_good_view_and_the_way_back_to_it() {
        let mut its = ItsView {
            drawn_for: Some(drawn_for(true)),
            looking: Some(json!("acme")),
            ..ItsView::default()
        };
        its.drew(Ok(text("acme")));
        its.looking = Some(json!("berlin"));
        its.drew(Err("it answered 503".to_owned()));
        assert_eq!(its.good.as_ref().unwrap().view, text("acme"));
        assert_eq!(its.looking, Some(json!("acme")));
        assert_eq!(its.trouble.as_ref().unwrap().at, Some(json!("berlin")));

        its.drawn_for = Some(drawn_for(false));
        its.drew(Err("it answered 503".to_owned()));
        assert!(its.good.is_none(), "it's no longer true");
        assert_eq!(its.looking, Some(json!("acme")));
    }

    #[test]
    fn what_a_click_sent_counts_until_the_gateway_says_it_too() {
        let to = |label: &str| {
            Some(SendsTo {
                label: label.to_owned(),
                value: Value::Null,
            })
        };
        let its = ItsView {
            told: Some(Told {
                before: None,
                now: to("acme/shop"),
            }),
            ..ItsView::default()
        };
        assert_eq!(its.sends_to(None), to("acme/shop"));
        assert_eq!(its.sends_to(to("acme/shop")), to("acme/shop"));
        assert_eq!(its.sends_to(to("acme/desk")), to("acme/desk"));
    }
}
