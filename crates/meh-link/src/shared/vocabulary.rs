use super::{State, setting::CantSet};
use crate::text_sanitize::on_one_line;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const MOST_WORDS: usize = 200;
pub const MOST_HEARD_AS: usize = 20;
pub const LONGEST: usize = 60;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VocabularyEntry {
    pub heard_as: BTreeSet<String>,
}

pub fn typed(words: &str) -> Result<String, CantSet> {
    let words = on_one_line(words);
    if !words.chars().any(char::is_alphanumeric) {
        return Err(CantSet::because("Type a name or word."));
    }
    if words.chars().count() > LONGEST {
        let why = format!("A name or word must be {LONGEST} characters or fewer.");
        return Err(CantSet::Refused(why));
    }
    Ok(words)
}

pub fn is_same(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

impl State {
    pub(crate) fn add_word(&mut self, word: &str) -> Result<(), CantSet> {
        let word = typed(word)?;
        if self.words.contains_key(&word) {
            return Ok(());
        }
        if let Some(its) = self.words.keys().find(|its| is_same(its, &word)) {
            return Err(CantSet::Refused(format!("{its} is already in the list.")));
        }
        if self.words.len() >= MOST_WORDS {
            let why = format!("You can have {MOST_WORDS} names and words at most.");
            return Err(CantSet::Refused(why));
        }
        self.words.insert(word, VocabularyEntry::default());
        Ok(())
    }

    pub(crate) fn hear_as(&mut self, word: &str, heard: &str) -> Result<(), CantSet> {
        let heard = typed(heard)?;
        if heard == word {
            return Err(CantSet::Refused(format!("{word} is how it's spelled.")));
        }
        let its = |of: &VocabularyEntry| of.heard_as.iter().any(|it| is_same(it, &heard));
        if let Some((other, _)) = self.words.iter().find(|(_, of)| its(of)) {
            return match other == word {
                true => Ok(()),
                false => Err(CantSet::Refused(format!(
                    "{heard} is already replaced with {other}."
                ))),
            };
        }
        let of = self.words.get_mut(word).ok_or(CantSet::Gone("word"))?;
        if of.heard_as.len() >= MOST_HEARD_AS {
            let why = format!("{word} can replace {MOST_HEARD_AS} others at most.");
            return Err(CantSet::Refused(why));
        }
        of.heard_as.insert(heard);
        Ok(())
    }

    pub(crate) fn no_longer_hear_as(&mut self, word: &str, heard: &str) {
        if let Some(of) = self.words.get_mut(word) {
            of.heard_as.remove(heard);
        }
    }
}
