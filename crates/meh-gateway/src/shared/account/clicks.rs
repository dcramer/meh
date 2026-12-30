use super::{changed_meanwhile, is_the_one_it_was_drawn_by, refused};
use crate::{GatewayError, Result, View};
use meh_link::{api::extensions::WriteToAccount, shared::State as Settings};
use meh_proto::{extension::ExtensionId, id::ClickId};
use std::collections::VecDeque;

const REMEMBERED: usize = 64;

fn chosen_meanwhile() -> GatewayError {
    refused("somewhere else was picked meanwhile")
}

struct Click {
    click: ClickId,
    extension: ExtensionId,
    mark: String,
    after_choice: u64,
    has_written: bool,
}

#[derive(Default)]
pub struct State {
    choices: u64,
    clicks: VecDeque<Click>,
}

impl State {
    fn begins(&mut self, click: ClickId, extension: ExtensionId, mark: &str) -> &mut Click {
        self.clicks.push_back(Click {
            click,
            extension,
            mark: mark.to_owned(),
            after_choice: self.choices,
            has_written: false,
        });
        if self.clicks.len() > REMEMBERED {
            self.clicks.pop_front();
        }
        self.clicks.back_mut().expect("it was just added")
    }

    pub(super) fn takes_its_place(&mut self, asked: &WriteToAccount) -> Result<()> {
        let known = self.clicks.iter().position(|its| its.click == asked.click);
        let its = match known {
            Some(at) => {
                let its = &mut self.clicks[at];
                if its.extension != asked.extension || its.mark != asked.mark {
                    return Err(changed_meanwhile());
                }
                its
            }
            None => self.begins(asked.click, asked.extension, &asked.mark),
        };
        match std::mem::replace(&mut its.has_written, true) {
            true => Err(refused("a click can make one change")),
            false => Ok(()),
        }
    }

    fn may_choose(&self, click: Option<ClickId>, settings: &Settings) -> Result<()> {
        let Some(click) = click else { return Ok(()) };
        let its = self.clicks.iter().find(|its| its.click == click);
        let its = its.ok_or_else(changed_meanwhile)?;
        is_the_one_it_was_drawn_by(settings, its.extension, &its.mark)?;
        self.is_still_the_last(its.after_choice)
    }

    fn chooses(&mut self, click: Option<ClickId>) -> u64 {
        self.choices += 1;
        let mut clicks = self.clicks.iter_mut();
        if let Some(its) = clicks.find(|its| Some(its.click) == click) {
            its.after_choice = self.choices;
        }
        self.choices
    }

    fn is_still_the_last(&self, choice: u64) -> Result<()> {
        match self.choices == choice {
            true => Ok(()),
            false => Err(chosen_meanwhile()),
        }
    }
}

pub struct Choice {
    number: u64,
    click: Option<ClickId>,
}

pub fn begins(view: &mut View, click: ClickId, extension: ExtensionId, mark: &str) {
    view.mine_mut::<State>().begins(click, extension, mark);
}

pub fn may_choose(view: &View, click: Option<ClickId>) -> Result<()> {
    let mine = view.mine::<State>();
    mine.may_choose(click, &view.index().state)
}

pub fn chooses(view: &mut View, click: Option<ClickId>) -> Choice {
    let number = view.mine_mut::<State>().chooses(click);
    Choice { number, click }
}

impl Choice {
    pub fn still_counts(&self, view: &View) -> Result<()> {
        view.mine::<State>().is_still_the_last(self.number)?;
        may_choose(view, self.click)
    }
}
