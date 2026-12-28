use meh_proto::id::ThreadId;
use serde_json::{Map, Value, json};
use std::{
    collections::BTreeMap,
    hash::{DefaultHasher, Hash as _, Hasher as _},
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct IdAliases(BTreeMap<String, String>);

fn real(word: &str) -> String {
    let mut hasher = DefaultHasher::new();
    word.hash(&mut hasher);
    format!("{:0>26}", format!("{:X}", hasher.finish()))
}

impl IdAliases {
    pub fn of(given: &mut Value) -> Self {
        let mut names = Self::default();
        for (of, list) in [("thread", "subthreads"), ("project", "threads")] {
            let Some(its) = given.get_mut(of).filter(|its| its.is_object()) else {
                continue;
            };
            names.takes(its, "id");
            for one in its
                .get_mut(list)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                names.takes(one, "id");
                names.takes(one, "parent");
            }
            for kept in ["saved", "saved_for_project", "activity"] {
                its.get_mut(kept)
                    .into_iter()
                    .for_each(|its| names.within(its));
            }
        }
        names
    }

    fn takes(&mut self, of: &mut Value, field: &str) {
        let Some(Value::String(word)) = of.get_mut(field) else {
            return;
        };
        if word.parse::<ThreadId>().is_err() {
            let real = real(word);
            self.0.insert(std::mem::replace(word, real.clone()), real);
        }
    }

    fn within(&self, its: &mut Value) {
        match its {
            Value::String(word) => {
                if let Some(real) = self.0.get(word) {
                    word.clone_from(real);
                }
            }
            Value::Array(all) => all.iter_mut().for_each(|its| self.within(its)),
            Value::Object(all) => all.values_mut().for_each(|its| self.within(its)),
            _ => {}
        }
    }

    pub fn known<T: serde::Serialize>(&self, it: T) -> Value {
        let mut it = json!(it);
        self.within(&mut it);
        it
    }

    pub fn back(&self, words: &str) -> String {
        let all = self.0.iter();
        all.fold(words.to_owned(), |words, (word, real)| {
            words.replace(real, word)
        })
    }

    pub fn of_real(&self) -> Option<Value> {
        let all = self.0.iter();
        let all: Map<_, _> = all
            .map(|(word, real)| (real.clone(), json!(word)))
            .collect();
        (!all.is_empty()).then_some(all.into())
    }
}
