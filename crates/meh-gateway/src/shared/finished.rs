use meh_link::api::notifications::Updated;
use meh_proto::id::DeviceId;

#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub what: Updated,
    pub version: String,
    pub on: Option<DeviceId>,
}

pub fn version_people_know(what: &Updated, version: &str) -> Option<String> {
    let has_one = matches!(what, Updated::Meh | Updated::Agent { .. });
    (has_one && !version.is_empty()).then(|| version.to_owned())
}
