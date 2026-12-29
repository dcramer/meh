use super::{ANSWERS_WITHIN, files::read_space_files, memory::read_space_memory};
use crate::{
    Gateway, Result, components::spaces, shared::access::Asker,
    workflows::for_agents::may_access_space,
};
use meh_link::{
    api::{
        spaces::{
            DEFAULT_SPACE_READ_BYTES, SpaceContext, SpaceFileText, SpaceFiles, SpaceLinkedProject,
            slice_utf8, valid_file_path,
        },
        worker_rpc,
    },
    rpc::RpcError,
};
use meh_proto::id::DeviceId;
use std::time::Duration;

const CONTEXT_FILES_WITHIN: Duration = Duration::from_secs(10);

fn is_binary_mime(mime: &str) -> bool {
    let mime = mime.split(';').next().unwrap_or(mime).trim();
    if mime.eq_ignore_ascii_case("image/svg+xml") {
        return false;
    }
    mime.starts_with("image/")
        || mime.starts_with("audio/")
        || mime.starts_with("video/")
        || matches!(
            mime,
            "application/pdf"
                | "application/zip"
                | "application/gzip"
                | "application/x-gzip"
                | "application/x-tar"
                | "application/wasm"
                | "model/gltf-binary"
        )
}

pub async fn read_space_context_for_agent(
    gateway: &Gateway,
    device: DeviceId,
    asked: worker_rpc::ReadSpaceContext,
) -> Result<SpaceContext> {
    let worker_rpc::ReadSpaceContext {
        space,
        thread,
        memory_offset,
        memory_limit,
    } = asked;
    let by: Asker = gateway.admits_worker(device)?.into();
    let (name, group, brief, linked_projects) = gateway.with(|core| {
        let view = core.view();
        may_access_space(view.index(), device, thread, space)?;
        let its = spaces::find_editable(&view, space)?;
        let inputs = spaces::inputs(&view, space, &its)?;
        let state = &view.index().state;
        let linked_projects: Vec<_> = its
            .linked_projects
            .iter()
            .filter_map(|id| {
                let project = state.projects.get(id)?;
                Some(SpaceLinkedProject {
                    name: project.name.clone(),
                    repository: project.repository(),
                })
            })
            .collect();
        Ok::<_, crate::GatewayError>((its.name, its.group, inputs.brief, linked_projects))
    })?;
    let (memory, files) = tokio::join!(
        read_space_memory(gateway, &by, space),
        read_space_files(gateway, &by, space, String::new(), CONTEXT_FILES_WITHIN),
    );
    let memory = match memory {
        Ok(memory) => memory,
        Err(_) => meh_link::api::spaces::SpaceMemory {
            unavailable: true,
            ..meh_link::api::spaces::SpaceMemory::default()
        },
    };
    let (files, files_unavailable) = match files {
        Ok(SpaceFiles::Folder { entries }) => (entries, false),
        Ok(SpaceFiles::File { .. }) | Err(_) => (vec![], true),
    };
    let slice = slice_utf8(
        &memory.text,
        memory_offset.unwrap_or(0),
        memory_limit.unwrap_or(DEFAULT_SPACE_READ_BYTES),
    );
    let memory_as_of_ms = (!memory.is_live).then_some(memory.as_of_ms).flatten();
    Ok(SpaceContext {
        name,
        group,
        brief,
        memory: slice.text.to_owned(),
        memory_bytes: slice.total_bytes,
        memory_offset: slice.offset,
        memory_truncated: slice.truncated || memory.oversized,
        next_offset: slice.next_offset,
        memory_live: memory.is_live,
        memory_as_of_ms,
        memory_oversized: memory.oversized,
        memory_unavailable: memory.unavailable,
        linked_projects,
        files,
        files_unavailable,
    })
}

pub async fn read_space_file_for_agent(
    gateway: &Gateway,
    device: DeviceId,
    asked: worker_rpc::ReadSpaceFile,
) -> Result<SpaceFileText> {
    let worker_rpc::ReadSpaceFile {
        space,
        thread,
        path,
        offset,
        limit,
    } = asked;
    let path = valid_file_path(&path).map_err(RpcError::from)?.to_owned();
    let by: Asker = gateway.admits_worker(device)?.into();
    gateway.with(|core| {
        let view = core.view();
        may_access_space(view.index(), device, thread, space)?;
        spaces::find_editable(&view, space)?;
        Ok::<_, crate::GatewayError>(())
    })?;
    let found = read_space_files(gateway, &by, space, path.clone(), ANSWERS_WITHIN).await?;
    let (mime, bytes) = match found {
        SpaceFiles::Folder { .. } => {
            return Err(RpcError::from(format!("\"{path}\" is a folder, not a file")).into());
        }
        SpaceFiles::File { mime, bytes, .. } => (mime, bytes),
    };
    if is_binary_mime(&mime) || bytes.0.contains(&0) {
        return Err(RpcError::from(format!(
            "\"{path}\" is a binary file and can't be read as text"
        ))
        .into());
    }
    let text = std::str::from_utf8(&bytes.0).map_err(|_| {
        RpcError::from(format!(
            "\"{path}\" isn't valid UTF-8 text and can't be read as text"
        ))
    })?;
    let slice = slice_utf8(
        text,
        offset.unwrap_or(0),
        limit.unwrap_or(DEFAULT_SPACE_READ_BYTES),
    );
    Ok(SpaceFileText {
        path,
        content: slice.text.to_owned(),
        bytes: slice.total_bytes,
        offset: slice.offset,
        truncated: slice.truncated,
        next_offset: slice.next_offset,
    })
}
