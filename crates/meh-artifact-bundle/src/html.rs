use crate::{MODULE_PREFIX, budget::InlineBudget, css, is_js_path, js, resolve_relative_path};
use meh_proto::artifact::{INDEX_HTML, guess_mime};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
struct Attr {
    name: String,
    value: Option<String>,
    val_start: usize,
    val_end: usize,
}

pub(crate) fn extract_inline_scripts(html: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    while i < len {
        if bytes[i] == b'<' {
            if html[i..].starts_with("<!--") {
                i = html[i + 4..].find("-->").map_or(len, |p| i + 4 + p + 3);
                continue;
            }
            if let Some((tag_name, attrs, tag_end, self_closing)) = parse_open_tag(html, i)
                && tag_name.eq_ignore_ascii_case("script")
                && !self_closing
            {
                let has_src = attrs.iter().any(|a| a.name.eq_ignore_ascii_case("src"));
                if let Some((body_end, close_end)) = find_close_tag(html, tag_end, "script") {
                    if !has_src {
                        out.push(&html[tag_end..body_end]);
                    }
                    i = close_end;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

pub(crate) fn rewrite_document(
    html: &str,
    manifest: &BTreeMap<String, Vec<u8>>,
    rewritten_modules: &BTreeMap<String, String>,
    budget: &InlineBudget,
    used_module_imports: &mut bool,
) -> String {
    let bytes = html.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len);
    let mut i = 0;

    while i < len && !budget.is_exceeded() {
        if bytes[i] != b'<' {
            let ch = html[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }

        if html[i..].starts_with("<!--") {
            let end = html[i + 4..].find("-->").map_or(len, |p| i + 4 + p + 3);
            out.push_str(&html[i..end]);
            i = end;
            continue;
        }

        let Some((tag_name, attrs, tag_end, self_closing)) = parse_open_tag(html, i) else {
            out.push('<');
            i += 1;
            continue;
        };
        let lower_tag = tag_name.to_ascii_lowercase();

        if lower_tag == "link" {
            let rel = attr_value(&attrs, "rel").map(str::to_ascii_lowercase);
            let href = attr_value(&attrs, "href");
            if rel
                .as_deref()
                .is_some_and(|r| r.split_whitespace().any(|w| w == "stylesheet"))
                && let Some(href_val) = href
                && let Some(resolved) = resolve_relative_path(INDEX_HTML, href_val)
                && let Some(css_bytes) = manifest.get(&resolved)
                && budget.spend(css_bytes.len())
            {
                let inlined = css::rewrite_css(
                    &String::from_utf8_lossy(css_bytes),
                    &resolved,
                    manifest,
                    budget,
                );
                out.push_str("<style>");
                out.push_str(&inlined);
                out.push_str("</style>");
                i = tag_end;
                continue;
            }
            if let Some(rewritten) =
                rewrite_tag_url_attrs(html, i, tag_end, &attrs, &["href"], manifest, budget)
            {
                out.push_str(&rewritten);
                i = tag_end;
                continue;
            }
        }

        if lower_tag == "style"
            && !self_closing
            && let Some((body_end, close_end)) = find_close_tag(html, tag_end, "style")
        {
            out.push_str(&html[i..tag_end]);
            let body = &html[tag_end..body_end];
            out.push_str(&css::rewrite_css(body, INDEX_HTML, manifest, budget));
            out.push_str(&html[body_end..close_end]);
            i = close_end;
            continue;
        }

        if lower_tag == "script"
            && !self_closing
            && let Some((body_end, close_end)) = find_close_tag(html, tag_end, "script")
        {
            let is_module =
                attr_value(&attrs, "type").is_some_and(|t| t.trim().eq_ignore_ascii_case("module"));
            if let Some(src_attr) = attrs.iter().find(|a| a.name.eq_ignore_ascii_case("src"))
                && let Some(src_val) = src_attr.value.as_deref()
                && let Some(resolved) = resolve_relative_path(INDEX_HTML, src_val)
                && let Some(file_bytes) = manifest.get(&resolved)
            {
                if is_module && is_js_path(&resolved) && rewritten_modules.contains_key(&resolved) {
                    *used_module_imports = true;
                    let spec = serde_json::to_string(&format!("{MODULE_PREFIX}{resolved}"))
                        .unwrap_or_else(|_| format!("\"{MODULE_PREFIX}{resolved}\""));
                    out.push_str(&format!("<script type=\"module\">import {spec};</script>"));
                    i = close_end;
                    continue;
                }
                let Some(uri) = budget.data_uri("text/javascript;charset=utf-8", file_bytes) else {
                    i = close_end;
                    continue;
                };
                let mut tag = String::new();
                tag.push_str(&html[i..src_attr.val_start]);
                tag.push('"');
                tag.push_str(&uri);
                tag.push('"');
                tag.push_str(&html[src_attr.val_end..tag_end]);
                out.push_str(&tag);
                out.push_str(&html[body_end..close_end]);
                i = close_end;
                continue;
            }

            if is_module {
                let body = &html[tag_end..body_end];
                let rewritten = js::rewrite_module(body, INDEX_HTML, manifest, budget);
                if rewritten.contains(MODULE_PREFIX) {
                    *used_module_imports = true;
                }
                out.push_str(&html[i..tag_end]);
                out.push_str(&rewritten);
                out.push_str(&html[body_end..close_end]);
                i = close_end;
                continue;
            }

            out.push_str(&html[i..close_end]);
            i = close_end;
            continue;
        }

        let url_attrs: &[&str] = match lower_tag.as_str() {
            "img" | "source" | "audio" | "track" => &["src"],
            "video" => &["src", "poster"],
            "image" => &["href", "xlink:href"],
            _ => &[],
        };
        if !url_attrs.is_empty()
            && let Some(rewritten) =
                rewrite_tag_url_attrs(html, i, tag_end, &attrs, url_attrs, manifest, budget)
        {
            out.push_str(&rewritten);
            i = tag_end;
            continue;
        }

        out.push_str(&html[i..tag_end]);
        i = tag_end;
    }

    out
}

pub(crate) fn inject_into_head(html: &str, head_snippet: &str) -> String {
    let bytes = html.as_bytes();
    let mut i = 0;
    let mut html_open_end: Option<usize> = None;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            if let Some(end) = html[i + 4..].find("-->") {
                i = i + 4 + end + 3;
                continue;
            }
            break;
        }
        let Some((tag_name, _attrs, tag_end, _self_closing)) = parse_open_tag(html, i) else {
            i += 1;
            continue;
        };
        let lower = tag_name.to_ascii_lowercase();
        if lower == "head" {
            return format!("{}{}{}", &html[..tag_end], head_snippet, &html[tag_end..]);
        }
        if lower == "html" && html_open_end.is_none() {
            html_open_end = Some(tag_end);
        }
        if matches!(lower.as_str(), "script" | "style") {
            if let Some((_, close_end)) = find_close_tag(html, tag_end, &lower) {
                i = close_end;
                continue;
            }
            break;
        }
        i = tag_end;
    }
    if let Some(at) = html_open_end {
        format!("{}<head>{head_snippet}</head>{}", &html[..at], &html[at..])
    } else {
        format!("<!doctype html><html><head>{head_snippet}</head><body>{html}</body></html>")
    }
}

fn rewrite_tag_url_attrs(
    html: &str,
    tag_start: usize,
    tag_end: usize,
    attrs: &[Attr],
    target_names: &[&str],
    manifest: &BTreeMap<String, Vec<u8>>,
    budget: &InlineBudget,
) -> Option<String> {
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    for attr in attrs {
        if !target_names
            .iter()
            .any(|name| attr.name.eq_ignore_ascii_case(name))
        {
            continue;
        }
        let Some(val) = attr.value.as_deref() else {
            continue;
        };
        let Some(resolved) = resolve_relative_path(INDEX_HTML, val) else {
            continue;
        };
        let Some(bytes) = manifest.get(&resolved) else {
            continue;
        };
        let uri = budget.data_uri(guess_mime(&resolved), bytes)?;
        replacements.push((attr.val_start, attr.val_end, format!("\"{uri}\"")));
    }
    if replacements.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(tag_end - tag_start);
    let mut cursor = tag_start;
    for (start, end, rep) in replacements {
        out.push_str(&html[cursor..start]);
        out.push_str(&rep);
        cursor = end;
    }
    out.push_str(&html[cursor..tag_end]);
    Some(out)
}

fn attr_value<'a>(attrs: &'a [Attr], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|a| a.name.eq_ignore_ascii_case(name))
        .and_then(|a| a.value.as_deref())
}

fn parse_open_tag(html: &str, start: usize) -> Option<(String, Vec<Attr>, usize, bool)> {
    let bytes = html.as_bytes();
    let len = bytes.len();
    if start + 1 >= len || bytes[start] != b'<' {
        return None;
    }
    let mut i = start + 1;
    if !bytes[i].is_ascii_alphabetic() {
        return None;
    }
    let name_start = i;
    while i < len && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'-' | b':')) {
        i += 1;
    }
    let tag_name = html[name_start..i].to_owned();
    let mut attrs = Vec::new();
    let mut self_closing = false;

    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            return None;
        }
        if bytes[i] == b'>' {
            return Some((tag_name, attrs, i + 1, self_closing));
        }
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'>' {
            self_closing = true;
            return Some((tag_name, attrs, i + 2, self_closing));
        }

        let attr_start = i;
        while i < len && !bytes[i].is_ascii_whitespace() && !matches!(bytes[i], b'=' | b'>' | b'/')
        {
            i += 1;
        }
        if i == attr_start {
            i += 1;
            continue;
        }
        let attr_name = html[attr_start..i].to_owned();
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i < len && bytes[i] == b'=' {
            i += 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i >= len {
                return None;
            }
            let val_start = i;
            let value = if bytes[i] == b'"' || bytes[i] == b'\'' {
                let quote = bytes[i];
                i += 1;
                let inner_start = i;
                while i < len && bytes[i] != quote {
                    i += 1;
                }
                let inner = html[inner_start..i].to_owned();
                if i < len {
                    i += 1;
                }
                inner
            } else {
                let inner_start = i;
                while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                html[inner_start..i].to_owned()
            };
            attrs.push(Attr {
                name: attr_name,
                value: Some(value),
                val_start,
                val_end: i,
            });
        } else {
            attrs.push(Attr {
                name: attr_name,
                value: None,
                val_start: i,
                val_end: i,
            });
        }
    }
    None
}

fn find_close_tag(html: &str, from: usize, tag: &str) -> Option<(usize, usize)> {
    let bytes = html.as_bytes();
    let mut pos = from;
    while let Some(rel) = html[pos..].find("</") {
        let abs = pos + rel;
        let name_start = abs + 2;
        let after = name_start + tag.len();
        let is_named = bytes
            .get(name_start..after)
            .is_some_and(|name| name.eq_ignore_ascii_case(tag.as_bytes()));
        let boundary = bytes
            .get(after)
            .is_some_and(|b| b.is_ascii_whitespace() || *b == b'/' || *b == b'>');
        if is_named
            && boundary
            && let Some(gt) = html[after..].find('>')
        {
            return Some((abs, after + gt + 1));
        }
        pos = name_start;
    }
    None
}
