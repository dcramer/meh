use meh_link::{release::Version, shared::is_newer_than};
use meh_proto::formatting::read_time;
use std::time::Duration;

const MINIMUM_AGE: Duration = Duration::from_secs(60 * 60);

#[derive(Clone)]
pub struct ReleasePolicy {
    pub max_version: Option<Version>,
    pub accepted_versions: Vec<Version>,
    pub is_requested: bool,
    pub now_ms: u64,
}

impl ReleasePolicy {
    pub fn accepts(
        &self,
        version: &str,
        shipped: &str,
        published: Option<&str>,
    ) -> Option<Version> {
        let published_by_ms = self.now_ms.saturating_sub(MINIMUM_AGE.as_millis() as u64);
        let is_old_enough = read_time(published?)? <= published_by_ms;
        let its: Version = version.parse().ok()?;
        let is_held_back = self.max_version.is_some_and(|max| its > max);
        let is_accepted = self.accepted_versions.contains(&its);
        let is_due = is_old_enough || is_accepted || self.is_requested;
        (is_due && !is_held_back && is_newer_than(version, shipped)).then_some(its)
    }
}
