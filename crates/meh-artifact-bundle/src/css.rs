use crate::{budget::InlineBudget, resolve_relative_path};
use meh_proto::artifact::guess_mime;
use std::collections::{BTreeMap, BTreeSet};

const MAX_IMPORT_DEPTH: usize = 8;

pub(crate) fn rewrite_css(
    css: &str,
    from_file: &str,
    manifest: &BTreeMap<String, Vec<u8>>,
    budget: &InlineBudget,
) -> String {
    let mut visited = BTreeSet::new();
    visited.insert(from_file.to_owned());
    let rewritten = rewrite_css_inner(css, from_file, manifest, budget, &mut visited, 0);
    escape_style_close(&rewritten)
}

fn rewrite_css_inner(
    css: &str,
    from_file: &str,
    manifest: &BTreeMap<String, Vec<u8>>,
    budget: &InlineBudget,
    visited: &mut BTreeSet<String>,
    depth: usize,
) -> String {
    let bytes = css.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;

    while i < len && !budget.is_exceeded() {
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            out.push_str(&css[start..i]);
            continue;
        }

        if bytes[i] == b'\'' || bytes[i] == b'"' {
            let start = i;
            i = skip_string(bytes, i);
            out.push_str(&css[start..i]);
            continue;
        }

        if bytes[i] == b'@'
            && depth < MAX_IMPORT_DEPTH
            && css[i..].len() >= 7
            && css[i..i + 7].eq_ignore_ascii_case("@import")
            && (i + 7 == len || !bytes[i + 7].is_ascii_alphanumeric())
            && let Some((inlined, next_i)) =
                try_inline_import(css, i, from_file, manifest, budget, visited, depth)
        {
            out.push_str(&inlined);
            i = next_i;
            continue;
        }

        if (bytes[i] == b'u' || bytes[i] == b'U')
            && css[i..].len() >= 4
            && css[i..i + 4].eq_ignore_ascii_case("url(")
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
            && let Some((replacement, next_i)) = try_inline_url(css, i, from_file, manifest, budget)
        {
            out.push_str(&replacement);
            i = next_i;
            continue;
        }

        let ch = css[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    out
}

fn try_inline_import(
    css: &str,
    start: usize,
    from_file: &str,
    manifest: &BTreeMap<String, Vec<u8>>,
    budget: &InlineBudget,
    visited: &mut BTreeSet<String>,
    depth: usize,
) -> Option<(String, usize)> {
    let bytes = css.as_bytes();
    let len = bytes.len();
    let mut i = start + 7;
    while i < len && bytes[i].is_ascii_whitespace() {
        i += 1;
    }

    let (raw_path, after_spec) = if i < len && (bytes[i] == b'\'' || bytes[i] == b'"') {
        let end = skip_string(bytes, i);
        (unquote(&css[i..end])?, end)
    } else if css[i..].len() >= 4 && css[i..i + 4].eq_ignore_ascii_case("url(") {
        let (arg, end) = parse_url_arg(css, i)?;
        (arg, end)
    } else {
        return None;
    };

    let mut j = after_spec;
    while j < len && bytes[j].is_ascii_whitespace() {
        j += 1;
    }
    if j >= len || bytes[j] != b';' {
        return None;
    }

    let resolved = resolve_relative_path(from_file, &raw_path)?;
    let target_bytes = manifest.get(&resolved)?;
    if !visited.insert(resolved.clone()) {
        return Some((String::new(), j + 1));
    }
    if !budget.spend(target_bytes.len()) {
        visited.remove(&resolved);
        return None;
    }
    let nested = rewrite_css_inner(
        &String::from_utf8_lossy(target_bytes),
        &resolved,
        manifest,
        budget,
        visited,
        depth + 1,
    );
    visited.remove(&resolved);
    Some((nested, j + 1))
}

fn try_inline_url(
    css: &str,
    start: usize,
    from_file: &str,
    manifest: &BTreeMap<String, Vec<u8>>,
    budget: &InlineBudget,
) -> Option<(String, usize)> {
    let (raw_path, end) = parse_url_arg(css, start)?;
    let resolved = resolve_relative_path(from_file, &raw_path)?;
    let target_bytes = manifest.get(&resolved)?;
    let mime = guess_mime(&resolved);
    let uri = budget.data_uri(mime, target_bytes)?;
    Some((format!("url(\"{uri}\")"), end))
}

fn parse_url_arg(css: &str, start: usize) -> Option<(String, usize)> {
    let bytes = css.as_bytes();
    let len = bytes.len();
    let mut i = start + 4;
    while i < len && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    if i >= len {
        return None;
    }
    if bytes[i] == b'\'' || bytes[i] == b'"' {
        let end = skip_string(bytes, i);
        let value = unquote(&css[i..end])?;
        let mut j = end;
        while j < len && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j < len && bytes[j] == b')' {
            return Some((value, j + 1));
        }
        return None;
    }
    let arg_start = i;
    while i < len && bytes[i] != b')' {
        i += 1;
    }
    if i >= len {
        return None;
    }
    Some((css[arg_start..i].trim().to_owned(), i + 1))
}

fn skip_string(bytes: &[u8], start: usize) -> usize {
    let quote = bytes[start];
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
        } else if bytes[i] == quote {
            return i + 1;
        } else {
            i += 1;
        }
    }
    bytes.len()
}

fn unquote(raw: &str) -> Option<String> {
    if raw.len() < 2 {
        return None;
    }
    Some(raw[1..raw.len() - 1].to_owned())
}

fn escape_style_close(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let lower = css.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(pos) = lower[cursor..].find("</style") {
        let abs = cursor + pos;
        out.push_str(&css[cursor..abs]);
        out.push_str("<\\/");
        out.push_str(&css[abs + 2..abs + 7]);
        cursor = abs + 7;
    }
    out.push_str(&css[cursor..]);
    out
}
