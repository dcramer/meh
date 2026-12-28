use crate::gateway::{Gateway, Result, components::skills, shared::access::WorkerCaller};

pub async fn skill_files(gateway: Gateway, caller: WorkerCaller, sum: String) -> Result<Vec<u8>> {
    skills::skill_archive_for_device(gateway, caller, sum).await
}
