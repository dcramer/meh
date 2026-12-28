use crate::harness::on_device;
use meh_proto::profile::Harness;

pub const SHARED: &str = "AGENTS.md";
pub const IMPORTS_SHARED: &str = "@AGENTS.md\n";

pub fn files_that_import() -> impl Iterator<Item = &'static str> {
    let all = Harness::IN_MEH.into_iter().map(on_device);
    let need_one = all.filter(|its| !its.reads_shared_instructions());
    need_one.filter_map(|its| its.instructions_in_a_project())
}
