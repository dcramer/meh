#[cfg(test)]
mod tests;

use crate::{
    gateway::{
        Gateway, Result,
        components::{
            github,
            projects::{found_on, looks_on, offers},
        },
        shared::{access::Caller, api::Routes},
    },
    now_ms,
};
use meh_link::api::{
    github::GetRepositories,
    projects::{GetProjectOffers, LookIn, ProjectOffers},
};

pub fn routes() -> Routes {
    Routes::default().on(get_project_offers)
}

async fn looks_on_github(gateway: &Gateway, caller: &Caller) -> Option<String> {
    let is_signed_in = gateway.with(|core| core.view().index().github.is_signed_in());
    if !is_signed_in {
        return None;
    }
    let asked = GetRepositories::default();
    match github::get_repositories(gateway.clone(), caller.clone(), asked).await {
        Ok(known) => known.trouble,
        Err(error) => Some(error.to_string()),
    }
}

async fn get_project_offers(
    gateway: Gateway,
    caller: Caller,
    asked: GetProjectOffers,
) -> Result<ProjectOffers> {
    let trouble = match (asked.look, asked.device) {
        (Some(LookIn::Device), Some(device)) => {
            let looked = looks_on(&gateway, &caller, device).await;
            looked.err().map(|error| error.to_string())
        }
        (Some(LookIn::GitHub), _) => looks_on_github(&gateway, &caller).await,
        (Some(LookIn::Device), None) | (None, _) => None,
    };
    let (settings, there, on_github, renames) = gateway.with(|core| {
        let mut view = core.view();
        let there = asked.device.map(|device| found_on(&mut view, device));
        let index = view.index();
        let is_signed_in = index.github.is_signed_in();
        let on_github = github::listed(&view).filter(|_| is_signed_in);
        let settings = index.state.clone();
        (settings, there, on_github, view.github().clone())
    });
    let as_of_ms = now_ms();
    let left = offers(
        &settings,
        &there.unwrap_or_default(),
        &on_github.unwrap_or_default(),
        &|name| renames.now_called(name),
    );
    Ok(ProjectOffers {
        offers: left.offers,
        some_are_projects: left.some_are_projects,
        trouble,
        as_of_ms,
    })
}
