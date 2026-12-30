use crate::{SpaceHost, SpaceIconPatch, SpaceUpdatePatch};
use meh_link::{
    api::{
        spaces::{GLYPHS, MAX_BRIEF_BYTES, SpaceIconOverride, valid_name},
        worker_rpc::ProjectBeside,
    },
    shared::ProjectIconOverride,
};
use meh_proto::id::ProjectId;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

pub const TOOL_NAME: &str = "space_update";

const DESCRIPTION: &str = "Update this Space's settings: rename it, replace its brief, link or \
unlink projects in its group, or update its icon. Changing name, brief, or linked projects \
regenerates AGENTS.md automatically (edit MEMORY.md directly on disk).";

pub fn definition(meta: Option<Map<String, Value>>) -> Value {
    let schema = json!({
        "type": "object",
        "additionalProperties": false,
        "properties": {
            "name": {
                "type": "string",
                "description": "New Space name (updates AGENTS.md and thread title)",
            },
            "brief": {
                "type": "string",
                "maxLength": MAX_BRIEF_BYTES,
                "description": "Replace the Space brief (regenerates AGENTS.md; empty string clears it)",
            },
            "link_projects": {
                "type": "array",
                "items": {"type": "string"},
                "minItems": 1,
                "description": "Project names, repos (owner/name), or IDs in this Space's group to link (additive)",
            },
            "unlink_projects": {
                "type": "array",
                "items": {"type": "string"},
                "minItems": 1,
                "description": "Project names, repos (owner/name), or IDs to unlink from this Space (subtractive)",
            },
            "icon": {
                "type": "object",
                "additionalProperties": false,
                "description": "Update the Space icon (replaces any existing custom icon; set tint, 1-2 letter label, or built-in glyph, upload a custom image via image path, or set reset: true / null to restore the default icon)",
                "properties": {
                    "reset": {
                        "type": "boolean",
                        "description": "Set true to reset the icon to default (do not combine with tint, label, glyph, or image)",
                    },
                    "tint": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 5,
                        "description": "Icon background color index (0-5)",
                    },
                    "label": {
                        "type": "string",
                        "minLength": 1,
                        "maxLength": 2,
                        "description": "1-2 letter monogram (letters only, e.g. \"LA\")",
                    },
                    "glyph": {
                        "type": "string",
                        "enum": GLYPHS,
                        "description": "Built-in icon glyph name",
                    },
                    "image": {
                        "type": "string",
                        "minLength": 1,
                        "description": "Path to a PNG, JPEG, WebP, ICO, or SVG image file to upload as the Space icon (max 1 MB, or 256 KB for SVG; relative to the thread's working directory or absolute, e.g. \"files/icon.png\"; do not combine with tint, label, glyph, or reset)",
                    },
                },
            },
        },
        "required": [],
    });
    let mut tool = json!({
        "name": TOOL_NAME,
        "description": DESCRIPTION,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": false,
            "destructiveHint": false,
            "idempotentHint": true,
            "openWorldHint": false,
        },
    });
    if let Some(extra) = meta.filter(|extra| !extra.is_empty()) {
        tool["_meta"] = Value::Object(extra);
    }
    tool
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IconInput {
    #[serde(default)]
    reset: bool,
    tint: Option<u8>,
    label: Option<String>,
    glyph: Option<String>,
    image: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdateInput {
    name: Option<String>,
    brief: Option<String>,
    link_projects: Option<Vec<String>>,
    unlink_projects: Option<Vec<String>>,
    #[serde(default, deserialize_with = "meh_proto::compat_serde::double_option")]
    icon: Option<Option<IconInput>>,
}

#[derive(Serialize)]
struct UpdateReply {
    updated: bool,
    id: String,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    group: Option<String>,
    linked_projects: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    icon: Option<SpaceIconOverride>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    brief_updated: bool,
    inputs_rev: u64,
    agents_md_updated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

fn parse_icon(icon: Option<Option<IconInput>>) -> Result<Option<SpaceIconPatch>, String> {
    let Some(icon) = icon else {
        return Ok(None);
    };
    let Some(IconInput {
        reset,
        tint,
        label,
        glyph,
        image,
    }) = icon
    else {
        return Ok(Some(SpaceIconPatch::Reset));
    };
    let has_style = tint.is_some() || label.is_some() || glyph.is_some();
    let has_image = image.is_some();
    if reset {
        if has_style || has_image {
            return Err("don't combine icon.reset with tint, label, glyph, or image".to_owned());
        }
        return Ok(Some(SpaceIconPatch::Reset));
    }
    if let Some(path) = image {
        if has_style {
            return Err("don't combine icon.image with tint, label, or glyph".to_owned());
        }
        let path = path.trim();
        if path.is_empty() {
            return Err("icon.image path can't be empty".to_owned());
        }
        return Ok(Some(SpaceIconPatch::ImagePath(path.to_owned())));
    }
    if !has_style {
        return Err(
            "icon must specify at least one of tint, label, glyph, or image, or set reset: true"
                .to_owned(),
        );
    }
    let raw = SpaceIconOverride {
        base: ProjectIconOverride {
            label,
            tint,
            image: None,
        },
        glyph,
    };
    let normalized = raw.normalized().map_err(|error| error.to_string())?;
    match normalized {
        Some(icon) => Ok(Some(SpaceIconPatch::Set(icon))),
        None => Err(
            "icon must specify at least one of tint, label, glyph, or image, or set reset: true"
                .to_owned(),
        ),
    }
}

fn resolve_project<'a>(
    all: &'a [ProjectBeside],
    wanted: &str,
) -> Result<&'a ProjectBeside, String> {
    let trimmed = wanted.trim();
    if trimmed.is_empty() {
        return Err("project names can't be empty".to_owned());
    }
    let matches = |its: &&ProjectBeside| {
        let repo = its.repository.as_deref().unwrap_or_default();
        its.id.to_string().eq_ignore_ascii_case(trimmed)
            || its.name.eq_ignore_ascii_case(trimmed)
            || repo.eq_ignore_ascii_case(trimmed)
    };
    let found: Vec<_> = all.iter().filter(matches).collect();
    match found.as_slice() {
        [only] => Ok(only),
        [] => Err(format!(
            "no project in this Space's group is called {trimmed} (check project_list)"
        )),
        many => {
            let ids: Vec<_> = many
                .iter()
                .map(|its| {
                    let repo = its.repository.as_deref().unwrap_or("no repository");
                    format!("{} ({repo})", its.id)
                })
                .collect();
            Err(format!(
                "{} projects are called {trimmed}; use one of their IDs: {}",
                many.len(),
                ids.join(", ")
            ))
        }
    }
}

fn resolve_project_list(
    all: &[ProjectBeside],
    field: &str,
    entries: Option<Vec<String>>,
) -> Result<BTreeSet<ProjectId>, String> {
    let Some(entries) = entries else {
        return Ok(BTreeSet::new());
    };
    if entries.is_empty() {
        return Err(format!("{field} must contain at least one project"));
    }
    let mut ids = BTreeSet::new();
    for entry in &entries {
        ids.insert(resolve_project(all, entry)?.id);
    }
    Ok(ids)
}

pub async fn execute(host: &dyn SpaceHost, arguments: Value) -> Result<String, String> {
    let input: UpdateInput =
        serde_json::from_value(arguments).map_err(|error| error.to_string())?;
    let name = input
        .name
        .as_deref()
        .map(valid_name)
        .transpose()
        .map_err(|error| error.to_string())?;
    if let Some(brief) = &input.brief
        && brief.len() > MAX_BRIEF_BYTES
    {
        return Err(format!(
            "a brief can have {} KB at most",
            MAX_BRIEF_BYTES / 1024
        ));
    }
    let icon = parse_icon(input.icon)?;
    let needs_projects = input.link_projects.is_some() || input.unlink_projects.is_some();
    let (link_projects, unlink_projects) = if needs_projects {
        let available = host.group_projects()?;
        let link = resolve_project_list(&available, "link_projects", input.link_projects)?;
        let unlink = resolve_project_list(&available, "unlink_projects", input.unlink_projects)?;
        if let Some(both) = link.intersection(&unlink).next() {
            let label = available
                .iter()
                .find(|its| its.id == *both)
                .map_or_else(|| both.to_string(), |its| its.name.clone());
            return Err(format!(
                "can't both link and unlink {label} in the same call"
            ));
        }
        (link, unlink)
    } else {
        (BTreeSet::new(), BTreeSet::new())
    };
    let brief_updated = input.brief.is_some();
    let patch = SpaceUpdatePatch {
        name,
        brief: input.brief,
        link_projects,
        unlink_projects,
        icon,
    };
    if patch.is_empty() {
        return Err(
            "provide at least one of name, brief, link_projects, unlink_projects, or icon"
                .to_owned(),
        );
    }
    let outcome = host.update_space(patch).await?;
    let mut linked_projects = outcome.linked_projects;
    linked_projects.sort();
    let reply = UpdateReply {
        updated: true,
        id: outcome.space.to_string(),
        name: outcome.summary.name,
        group: outcome.summary.group,
        linked_projects,
        icon: outcome.summary.icon,
        brief_updated,
        inputs_rev: outcome.summary.inputs_rev,
        agents_md_updated: outcome.agents_md_updated,
        note: outcome.note,
    };
    serde_json::to_string(&reply).map_err(|error| error.to_string())
}
