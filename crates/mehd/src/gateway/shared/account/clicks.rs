use super::{changed_meanwhile, is_the_one_it_was_drawn_by, refused};
use crate::gateway::{GatewayError, Result, View};
use meh_link::{api::extensions::WriteToAccount, shared::State as Settings};
use meh_proto::{extension::ExtensionId, id::ClickId};
use std::collections::VecDeque;

const REMEMBERED: usize = 64;

fn chosen_meanwhile() -> GatewayError {
    refused("somewhere else was picked meanwhile")
}

struct Wrote {
    click: ClickId,
    extension: ExtensionId,
    mark: String,
    after_choice: u64,
}

#[derive(Default)]
pub struct State {
    choices: u64,
    wrote: VecDeque<Wrote>,
}

impl State {
    pub(super) fn takes_its_place(&mut self, asked: &WriteToAccount) -> Result<()> {
        if self.wrote.iter().any(|wrote| wrote.click == asked.click) {
            return Err(refused("a click can make one change"));
        }
        self.wrote.push_back(Wrote {
            click: asked.click,
            extension: asked.extension,
            mark: asked.mark.clone(),
            after_choice: self.choices,
        });
        if self.wrote.len() > REMEMBERED {
            self.wrote.pop_front();
        }
        Ok(())
    }

    fn may_choose(&self, click: Option<ClickId>, settings: &Settings) -> Result<()> {
        let Some(click) = click else { return Ok(()) };
        let wrote = self.wrote.iter().find(|wrote| wrote.click == click);
        let wrote = wrote.ok_or_else(changed_meanwhile)?;
        is_the_one_it_was_drawn_by(settings, wrote.extension, &wrote.mark)?;
        self.is_still_the_last(wrote.after_choice)
    }

    fn chooses(&mut self, click: Option<ClickId>) -> u64 {
        self.choices += 1;
        let mut wrote = self.wrote.iter_mut();
        if let Some(its) = wrote.find(|wrote| Some(wrote.click) == click) {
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
