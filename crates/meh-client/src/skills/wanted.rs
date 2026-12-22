use super::{Id, Origin, details::Which, source};
use crate::{
    todos::{Logo, logo_of},
    words::count,
};
use meh_link::{
    api::Index,
    shared::{SkillsFrom, SourceMark},
};

const REPOSITORY: &str = "book-open";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub words: String,
    pub logo: Logo,
    pub first: Which,
}

pub fn wanted(index: &Index, from: SourceMark) -> Option<Wanted> {
    let mut all = index.wanted_skills_that_are_off().map(|(its, ..)| its);
    let (origin, logo) = match all.find(|its| its.as_mark() == from)? {
        SkillsFrom::Connector(whose) => {
            let (_, logo) = logo_of(index, *whose)?;
            (Origin::Connector(*whose), logo)
        }
        SkillsFrom::Repository(repository) => {
            let logo = Logo::Extension(REPOSITORY.to_owned());
            (Origin::Repository(Id::of(repository)), logo)
        }
    };
    let source = source(index, origin)?;
    let (name, its) = (&source.name, source.wanted());
    let first = its.first()?.which.clone();
    let words = match its.len() {
        1 => format!("An agent wants {} from {name}", first.name()),
        many => format!("Agents want {} from {name}", count(many as u64, "skill")),
    };
    Some(Wanted { words, logo, first })
}
