use super::{ENCRYPTED, Inside, Why, decisions::GITHUB, decisions::Wants};
use crate::passage::Errand;
use axum::{
    body::Body,
    http::{Method, Request, header::CONTENT_TYPE},
    response::Response,
};
use std::time::Duration;
use tokio::time::timeout;

const SAYS_WHAT_IT_CHANGES_WITHIN: Duration = Duration::from_secs(60);
const LARGE_FILES: &str = "info/lfs/";

fn asked_for(path: &str) -> Option<(String, String)> {
    let mut parts = path.strip_prefix('/')?.splitn(3, '/');
    let (owner, name, rest) = (parts.next()?, parts.next()?, parts.next()?);
    let name = name.strip_suffix(".git").unwrap_or(name);
    Some((format!("{owner}/{name}"), rest.to_owned()))
}

fn is_from_git(errand: &Errand) -> bool {
    let kind = format!("application/x-{}-request", errand.rest);
    let said = errand.headers.get(CONTENT_TYPE);
    let is_its_kind = errand.method != Method::POST || said.is_some_and(|said| *said == *kind);
    errand.is_known() && !errand.rest.starts_with(LARGE_FILES) && is_its_kind
}

impl Inside {
    pub async fn git(&self, request: Request<Body>) -> Response {
        let no = |why| self.refuses(GITHUB, ENCRYPTED, why).answer();
        let (parts, body) = request.into_parts();
        let Some((repository, rest)) = asked_for(parts.uri.path()) else {
            return no(Why::NotGit);
        };
        let wants = Wants::Repository(&repository);
        if let Err(refused) = self.decides(GITHUB, ENCRYPTED, &wants) {
            return refused.answer();
        }
        let mut errand = Errand::to(self.lodger.repository.clone(), &rest, parts, body);
        if !is_from_git(&errand) {
            return no(Why::NotGit);
        }
        if errand.is_a_push() {
            let changes = timeout(SAYS_WHAT_IT_CHANGES_WITHIN, errand.would_change()).await;
            let Ok(Some(names)) = changes else {
                return no(Why::Unclear);
            };
            let wants = Wants::ToPush(&names);
            if let Err(refused) = self.decides(GITHUB, ENCRYPTED, &wants) {
                return refused.answer();
            }
        }
        self.keeper.carries(errand).await
    }
}
