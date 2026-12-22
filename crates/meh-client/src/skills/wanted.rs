use super::{Id, details::Which, read};
use crate::{
    connectors,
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
    let all = index.wanted_skills_that_are_off();
    let mut its: Vec<_> = all.filter(|(its, ..)| its.as_mark() == from).collect();
    its.sort_by_key(|(_, which, asked)| (asked.at_ms, *which));
    let (source, which, _) = *its.first()?;
    let (name, logo, first) = match source {
        SkillsFrom::Connector(whose) => {
            let row = connectors::row_of(index, *whose)?;
            let skill = row.skills.all.into_iter().find(|its| its.is.uri == which)?;
            let (_, logo) = logo_of(index, *whose)?;
            (row.name, logo, Which::Connector(skill.is))
        }
        SkillsFrom::Repository(repository) => {
            let its = read(index, repository, index.state.skills.get(repository)?);
            let first = Which::Repository {
                id: Id::of(repository),
                repository: repository.clone(),
                skill: which.to_owned(),
            };
            (its.name, Logo::Extension(REPOSITORY.to_owned()), first)
        }
    };
    let words = match its.len() {
        1 => format!("An agent wants {} from {name}", first.name()),
        many => format!("Agents want {} from {name}", count(many as u64, "skill")),
    };
    Some(Wanted { words, logo, first })
}
