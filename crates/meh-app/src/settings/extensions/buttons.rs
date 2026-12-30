use super::dialog::Dialog;
use crate::{
    overlays::then,
    shell::{At, Shell},
    theme::look,
    ui::{self, Weight},
    ui_inspector,
};
use gpui_kit::*;
use meh_client::{
    actions::{InWords as _, NotDone},
    query::Fresh,
};
use meh_link::api::{
    extensions::{
        CheckExtension, ExtensionFrom,
        view_model::{Adds, Another, Button, ExtensionAction},
    },
    settings::Change,
};
use meh_proto::extension::ExtensionId;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq)]
pub enum Take {
    Add,
    Update,
}

impl Take {
    fn of(adds: &Adds) -> Self {
        match adds.adds.from {
            ExtensionFrom::Update { .. } => Self::Update,
            _ => Self::Add,
        }
    }

    fn does(self, name: &str) -> String {
        match self {
            Self::Add => format!("add {name}"),
            Self::Update => format!("update {name}"),
        }
    }
}

struct Going {
    take: Take,
    has_ended: bool,
}

#[derive(Default)]
pub struct State {
    going: BTreeMap<String, Going>,
    pub trouble: Option<String>,
    pub refused_server: Option<(ExtensionId, String)>,
    pub dialog: Option<Dialog>,
}

impl State {
    pub fn start_over(self) -> Self {
        Self {
            going: self.going,
            ..Self::default()
        }
    }

    pub fn is_going(&self, id: &str, take: Take) -> bool {
        self.going.get(id).is_some_and(|its| its.take == take)
    }

    fn is_busy(&self, id: &str) -> bool {
        self.going.contains_key(id)
    }

    pub fn is_updating(&self, all: &[Adds]) -> bool {
        let mut all = all.iter();
        all.any(|it| self.is_going(&it.adds.extension(), Take::Update))
    }

    fn begins(&mut self, id: String, take: Take) {
        let has_ended = false;
        self.going.insert(id, Going { take, has_ended });
    }

    fn ends(&mut self, id: &str, worked: bool) {
        match self.going.get_mut(id) {
            Some(its) if worked => its.has_ended = true,
            _ => drop(self.going.remove(id)),
        }
    }

    pub fn follow(&mut self, shown: &[Fresh]) {
        let is_settled = |it: &Fresh| matches!(it, Fresh::Now | Fresh::Failed(_));
        if shown.iter().all(is_settled) {
            self.going.retain(|_, its| !its.has_ended);
        }
    }
}

impl Shell {
    pub fn drawn_button(
        &self,
        it: &Button,
        of: &str,
        weight: Weight,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let key = SharedString::from(format!("{}-{of}", it.label));
        let drawn = match it.does {
            ExtensionAction::Unknown => return None,
            ExtensionAction::Checks(_) | ExtensionAction::ChecksTools { .. } => {
                let icon = ui::icon("refresh-cw").text_color(look(cx).quiet);
                ui::icon_button_with(icon, key, it.name.clone(), &self.holes, cx)
            }
            _ => ui::button_named(key, it.name.clone(), it.label.clone(), weight, cx),
        };
        let busy = match &it.does {
            ExtensionAction::AddsFromRepository(add) => {
                self.fields.extensions.is_busy(&add.extension)
            }
            ExtensionAction::Adds { .. } => self.fields.extensions.is_going(of, Take::Add),
            _ => false,
        };
        if busy {
            return Some(
                ui::button_progress(drawn, weight, cx)
                    .opacity(0.5)
                    .children(ui_inspector::off(true)),
            );
        }
        let it = it.clone();
        Some(drawn.on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            shell.press(it.clone(), window, cx);
        })))
    }

    pub fn press(&mut self, button: Button, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asks) = button.asks.clone() else {
            return self.goes_ahead(button, window, cx);
        };
        if let [adds] = button.does.adds()
            && Take::of(adds) == Take::Add
            && let Ok(id) = adds.adds.extension().parse()
        {
            return self.ask_to_add(id, asks, adds.clone(), window, cx);
        }
        let removes = matches!(
            button.does,
            ExtensionAction::Removes { .. } | ExtensionAction::RemovesRepository(_)
        );
        let agree = then(move |shell: &mut Self, window, cx| {
            shell.goes_ahead(button.clone(), window, cx);
        });
        self.ask(asks, removes, agree, window, cx);
    }

    fn goes_ahead(&mut self, button: Button, window: &mut Window, cx: &mut Context<Self>) {
        match button.does {
            ExtensionAction::Adds { each } => self.takes(each, window, cx),
            ExtensionAction::Keeps(keeps) => {
                let asked = button.asks.into_iter().flat_map(|asks| asks.extensions);
                let names: Vec<_> = asked.map(|it| it.name).collect();
                let what = format!("keep {}", names.concat());
                let keeps = keeps.said_as(what.clone());
                self.does_then(keeps, window, cx, move |shell, ended, window, cx| {
                    if let Some(Some(another)) = ended.transpose()?.as_deref() {
                        shell.asks_again(&what, another, window, cx);
                    }
                    Ok(())
                });
            }
            ExtensionAction::AddsFromRepository(adds) => {
                let extension = adds.extension.clone();
                let asked = button.asks.into_iter().flat_map(|asks| asks.extensions);
                let state = &self.hub.read(cx).index.state;
                let name = asked.map(|it| it.name).next();
                let name = name.unwrap_or_else(|| state.extension_name(&extension));
                let take = match button.label.as_str() {
                    "Add" => Take::Add,
                    _ => Take::Update,
                };
                let what = take.does(&name);
                self.fields.extensions.begins(extension.clone(), take);
                let adds = adds.said_as(what.clone());
                self.does_then(adds, window, cx, move |shell, ended, window, cx| {
                    let worked = matches!(&ended, Some(Ok(answer)) if answer.is_none());
                    shell.fields.extensions.ends(&extension, worked);
                    if let Some(Some(another)) = ended.transpose()?.as_deref() {
                        shell.asks_again(&what, another, window, cx);
                    }
                    Ok(())
                });
            }
            ExtensionAction::RemovesRepository(removes) => self.does(removes, cx),
            ExtensionAction::LetsRun(lets) => self.tell(lets, cx),
            ExtensionAction::Removes { extension } => {
                let extension = extension.to_string();
                self.change(Change::RemoveExtension { extension }, cx);
            }
            ExtensionAction::SetsUp { extension } => self.set_up_extension(extension, window, cx),
            ExtensionAction::Checks(checks) => self.checks_extension(checks, window, cx),
            ExtensionAction::Installs(installs) => self.does(installs, cx),
            ExtensionAction::UpdatesCommand(updates) => self.does(updates, cx),
            ExtensionAction::ChecksTools { extension } => self.check_again(extension.into(), cx),
            ExtensionAction::RemovesConnector { connector } => {
                self.confirm_removing_connector(connector, window, cx);
            }
            ExtensionAction::Opens { thread } => self.go(At::Thread(thread), window, cx),
            ExtensionAction::Unknown => {}
        }
    }

    fn checks_extension(&mut self, it: CheckExtension, window: &Window, cx: &mut Context<Self>) {
        self.fields.extensions.trouble = None;
        self.does_then(it, window, cx, |shell, checked, _, _| {
            if let Some(Err(NotDone { problem, .. })) = checked {
                let words = format!("{}: {}", problem.what, problem.why);
                shell.fields.extensions.trouble = Some(words);
            }
            Ok(())
        });
    }

    fn asks_again(
        &mut self,
        what: &str,
        another: &Another,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.failed(format!("Couldn't {what}"), &another.why, cx);
        if another.now.asks.is_some() && self.over.is_none() {
            self.press(another.now.clone(), window, cx);
        }
    }

    pub fn takes(&mut self, all: Vec<Adds>, window: &Window, cx: &mut Context<Self>) {
        let mut left = BTreeSet::new();
        for it in &all {
            let id = it.adds.extension();
            self.fields.extensions.begins(id.clone(), Take::of(it));
            left.insert(id);
        }
        let hub = self.hub.clone();
        cx.spawn_in(window, async move |shell, cx| {
            for it in all {
                let (extension, what) = (it.adds.extension(), Take::of(&it).does(&it.name));
                let adds = it.adds.said_as(what.clone());
                let doing = hub.update(cx, |hub, cx| hub.does(adds, cx));
                let Some(ended) = doing.ended().await else {
                    break;
                };
                left.remove(&extension);
                let is_shown = shell.update_in(cx, |shell, window, cx| {
                    let worked = matches!(&ended, Ok(answer) if answer.is_none());
                    shell.fields.extensions.ends(&extension, worked);
                    match ended {
                        Ok(answer) => {
                            if let Some(another) = answer.as_ref()
                                && !shell.asks_again_in_dialog(&extension, another, cx)
                            {
                                shell.asks_again(&what, another, window, cx);
                            }
                            false
                        }
                        Err(why) => shell.couldnt_add_in_dialog(&extension, &why.words(), cx),
                    }
                });
                if is_shown.unwrap_or(false) {
                    doing.is_heard();
                }
            }
            let _ = shell.update(cx, |shell, cx| {
                for id in &left {
                    shell.fields.extensions.ends(id, false);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn its_going_until_whats_shown_is_newer() {
        let mut taking = State::default();
        taking.begins("own:toy".to_owned(), Take::Update);
        taking.follow(&[Fresh::Now]);
        assert!(taking.is_going("own:toy", Take::Update));
        assert!(!taking.is_going("own:toy", Take::Add));
        taking.ends("own:toy", true);
        for old in [Fresh::Coming, Fresh::AsOf("As of now".to_owned())] {
            taking.follow(&[Fresh::Now, old]);
            assert!(taking.is_going("own:toy", Take::Update));
        }
        taking.follow(&[Fresh::Now, Fresh::Now]);
        assert!(!taking.is_going("own:toy", Take::Update));
    }

    #[test]
    fn one_that_didnt_work_is_over_at_once() {
        let mut taking = State::default();
        taking.begins("own:toy".to_owned(), Take::Add);
        taking.ends("own:toy", false);
        assert!(!taking.is_going("own:toy", Take::Add), "also while offline");
    }
}
