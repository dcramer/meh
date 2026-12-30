use crate::{
    cli_error::{self, CliError},
    local_device::{LocalDevice, file_transfers::FileContents},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use meh_cards::{card_meta::LARGEST_FILE, check, detect_image_mime, is_one};
use meh_proto::{
    cards::{Kind, mime_of},
    content::{Block, Data, Looks, MODEL},
    id::ThreadId,
};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

const MOST_DELIVERY: u64 = 50 * 1024 * 1024;
const UNKNOWN_KIND: &str = "application/octet-stream";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Show {
    files: Vec<String>,
    title: Option<String>,
}

pub async fn shown(
    local_device: &LocalDevice,
    thread: ThreadId,
    show: &Show,
) -> cli_error::Result<(Vec<Block>, Option<String>, Vec<String>)> {
    if show.files.is_empty() {
        return Err(CliError::usage("give at least one file"));
    }
    let title = show
        .title
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned);
    let base = local_device
        .worker()
        .habitat(thread)
        .ok()
        .map(|habitat| habitat.work_dir());
    let rels = relative_names(&show.files, base.as_deref(), Some(local_device.user()));
    let mut left = MOST_DELIVERY;
    let mut all = Vec::with_capacity(show.files.len());
    let mut delivered = Vec::with_capacity(show.files.len());
    for (file, rel) in show.files.iter().zip(rels) {
        let cap = left.min(LARGEST_FILE as u64);
        let read = local_device.read_file(thread, file, cap).await?;
        left = left.saturating_sub(read.bytes.len() as u64);
        delivered.push(rel.clone());
        all.push(block_of(FileContents {
            name: rel,
            bytes: read.bytes,
        })?);
    }
    Ok((all, title, delivered))
}

fn resolve_raw(raw: &str, base: Option<&Path>, home: Option<&Path>) -> String {
    let unified = raw.replace('\\', "/");
    if let Some(rest) = unified.strip_prefix("~/")
        && let Some(home) = home
    {
        return format!("{}/{rest}", home.to_string_lossy().replace('\\', "/"));
    }
    if unified == "~"
        && let Some(home) = home
    {
        return home.to_string_lossy().replace('\\', "/");
    }
    let is_abs = unified.starts_with('/')
        || unified
            .as_bytes()
            .get(1)
            .is_some_and(|b| *b == b':' && unified.as_bytes()[0].is_ascii_alphabetic());
    if !is_abs
        && !unified.starts_with("~/")
        && let Some(base) = base
    {
        return format!("{}/{unified}", base.to_string_lossy().replace('\\', "/"));
    }
    unified
}

fn normalize_path(raw: &str) -> Vec<String> {
    let unified = raw.replace('\\', "/");
    let has_root = unified.starts_with('/');
    let mut parts: Vec<String> = vec![];
    if has_root {
        parts.push(String::new());
    }
    for seg in unified.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| !p.is_empty() && p != "..") {
                    parts.pop();
                } else if !has_root {
                    parts.push("..".to_owned());
                }
            }
            seg => parts.push(seg.to_owned()),
        }
    }
    parts
}

fn relative_names(files: &[String], base: Option<&Path>, home: Option<&Path>) -> Vec<String> {
    let parsed: Vec<Vec<String>> = files
        .iter()
        .map(|f| normalize_path(&resolve_raw(f, base, home)))
        .collect();
    if parsed.len() == 1 {
        return vec![basename(&parsed[0])];
    }
    let dirs: Vec<&[String]> = parsed
        .iter()
        .map(|parts| {
            let len = parts.len().saturating_sub(1);
            &parts[..len]
        })
        .collect();
    let min_dir = dirs.iter().map(|d| d.len()).min().unwrap_or(0);
    let mut common = 0;
    while common < min_dir {
        let candidate = &dirs[0][common];
        if dirs.iter().all(|d| &d[common] == candidate) {
            common += 1;
        } else {
            break;
        }
    }
    let has_meaningful_common = common > 0 && !(common == 1 && dirs[0][0].is_empty());
    if has_meaningful_common {
        return parsed
            .iter()
            .map(|parts| {
                let rest = &parts[common..];
                match rest.is_empty() {
                    true => basename(parts),
                    false => rest.join("/"),
                }
            })
            .collect();
    }
    let bases: Vec<String> = parsed.iter().map(|p| basename(p)).collect();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for b in &bases {
        *counts.entry(b.as_str()).or_default() += 1;
    }
    if counts.values().all(|&n| n == 1) {
        return bases;
    }
    parsed
        .iter()
        .map(|parts| {
            let non_empty: Vec<&str> = parts
                .iter()
                .map(String::as_str)
                .filter(|s| !s.is_empty())
                .collect();
            match non_empty.is_empty() {
                true => "file".to_owned(),
                false => non_empty.join("/"),
            }
        })
        .collect()
}

fn basename(parts: &[String]) -> String {
    parts
        .iter()
        .rev()
        .find(|part| !part.is_empty())
        .cloned()
        .unwrap_or_else(|| "file".to_owned())
}

fn encode_uri_segment(seg: &str) -> String {
    let mut out = String::with_capacity(seg.len());
    for ch in seg.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | '~') {
            out.push(ch);
        } else {
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            for b in s.as_bytes() {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

fn shown_uri(rel: &str) -> String {
    let encoded: Vec<String> = rel.split('/').map(encode_uri_segment).collect();
    format!("meh://shown/{}", encoded.join("/"))
}

fn block_of(FileContents { name, bytes }: FileContents) -> cli_error::Result<Block> {
    if let Some(mime) = detect_image_mime(&bytes) {
        return Ok(Block::Image {
            mime: mime.to_owned(),
            data: Data::Base64(STANDARD.encode(bytes)),
            name: Some(name),
            looks: Looks::default(),
        });
    }
    if is_one(&bytes) {
        check(&bytes).map_err(|why| CliError::usage(format!("{name} {why}")))?;
        return Ok(Block::Resource {
            uri: shown_uri(&name),
            mime: MODEL.to_owned(),
            data: Data::Base64(STANDARD.encode(bytes)),
            looks: Looks::default(),
            card: None,
        });
    }
    let known = mime_of(&name);
    let is_utf8 = std::str::from_utf8(&bytes).is_ok();
    let mime = known.unwrap_or(match is_utf8 {
        true => "text/plain",
        false => UNKNOWN_KIND,
    });
    let kind = Kind::of_file(mime, &name, is_utf8);
    let data = if kind.is_text() && is_utf8 {
        Data::Text(String::from_utf8(bytes).expect("checked utf-8"))
    } else {
        Data::Base64(STANDARD.encode(bytes))
    };
    Ok(Block::Resource {
        uri: shown_uri(&name),
        mime: mime.to_owned(),
        data,
        looks: Looks::default(),
        card: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use meh_testing::media::{cube, glb};

    #[test]
    fn a_model_is_shown_as_a_file_that_older_apps_can_save() {
        let (name, bytes) = ("cube.glb".to_owned(), glb(&cube(), b""));
        let shown = block_of(FileContents { name, bytes }).unwrap();
        let Block::Resource { uri, mime, .. } = shown else {
            panic!("{shown:?}");
        };
        assert_eq!((&*uri, &*mime), ("meh://shown/cube.glb", MODEL));
        let (name, bytes) = ("empty.glb".to_owned(), b"glTF".to_vec());
        let why = block_of(FileContents { name, bytes })
            .unwrap_err()
            .to_string();
        assert!(why.contains("empty.glb is damaged"), "{why}");
    }

    #[test]
    fn files_of_any_kind_become_matching_blocks() {
        let gif = block_of(FileContents {
            name: "a.png".into(),
            bytes: b"GIF89a\x01\x00\x01\x00".to_vec(),
        })
        .unwrap();
        assert!(matches!(gif, Block::Image { mime, .. } if mime == "image/gif"));

        let md = block_of(FileContents {
            name: "report.md".into(),
            bytes: b"# Critic\n\nSee [21](21.jpg).".to_vec(),
        })
        .unwrap();
        assert!(matches!(
            md,
            Block::Resource { ref uri, ref mime, data: Data::Text(_), .. }
            if uri == "meh://shown/report.md" && mime == "text/markdown"
        ));

        let bin = block_of(FileContents {
            name: "archive.bin".into(),
            bytes: vec![0xff, 0xfe, 0x00, 0x01],
        })
        .unwrap();
        assert!(matches!(
            bin,
            Block::Resource { ref uri, ref mime, data: Data::Base64(_), .. }
            if uri == "meh://shown/archive.bin" && mime == UNKNOWN_KIND
        ));
    }

    #[test]
    fn relative_names_strip_the_common_folder_and_keep_subfolders() {
        let base = Path::new("/w/tree");
        let home = Path::new("/home/alice");
        let files = [
            "~/.local/share/holdouts-models/critic/report.md",
            "~/.local/share/holdouts-models/critic/21.jpg",
            "~/.local/share/holdouts-models/critic/sheets/01.jpg",
        ]
        .map(str::to_owned);
        assert_eq!(
            relative_names(&files, Some(base), Some(home)),
            ["report.md", "21.jpg", "sheets/01.jpg"]
        );
        let rel = ["report.md", "sheets/21.jpg"].map(str::to_owned);
        assert_eq!(
            relative_names(&rel, Some(base), Some(home)),
            ["report.md", "sheets/21.jpg"]
        );
        let mixed = ["/w/tree/critic/report.md", "critic/sheets/21.jpg"].map(str::to_owned);
        assert_eq!(
            relative_names(&mixed, Some(base), Some(home)),
            ["report.md", "sheets/21.jpg"]
        );
        let disjoint = ["/tmp/a.md", "/var/b.png"].map(str::to_owned);
        assert_eq!(
            relative_names(&disjoint, Some(base), Some(home)),
            ["a.md", "b.png"]
        );
        let colliding = ["/a/report.md", "/b/report.md"].map(str::to_owned);
        assert_eq!(
            relative_names(&colliding, Some(base), Some(home)),
            ["a/report.md", "b/report.md"]
        );
        let one = ["~/.local/share/holdouts-models/critic/report.md".to_owned()];
        assert_eq!(relative_names(&one, Some(base), Some(home)), ["report.md"]);
    }
}
