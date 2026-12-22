use meh_link::api::notifications::Updated;
use meh_proto::id::DeviceId;

#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub what: Updated,
    pub version: String,
    pub on: Option<DeviceId>,
}
