use url::Url;

const COMMENT: &str = "<!--";
const COMMENT_ENDS: &str = "-->";
pub const HEAD_ENDS: &[u8] = b"</head";

struct Named {
    at: Url,
    is_for_a_phone: bool,
    side: Option<u32>,
}

pub fn icons_named(page: &str, address: &Url) -> Vec<Url> {
    let mut base = address.clone();
    let mut has_base = false;
    let mut links = vec![];
    for tag in tags(page) {
        if tag.name.eq_ignore_ascii_case("base") && !has_base {
            let href = tag.value("href").and_then(|href| address.join(&href).ok());
            if let Some(href) = href {
                (base, has_base) = (href, true);
            }
        }
        if tag.name.eq_ignore_ascii_case("link") {
            links.push(tag);
        }
    }
    let mut named: Vec<_> = links.iter().filter_map(|tag| named(tag, &base)).collect();
    named.sort_by_key(|it| (it.is_for_a_phone, order(it.side)));
    let mut found: Vec<Url> = vec![];
    for it in named {
        if !found.contains(&it.at) {
            found.push(it.at);
        }
    }
    found
}

fn order(side: Option<u32>) -> (u8, u32) {
    match side {
        Some(side @ 64..) => (0, side),
        Some(side @ 32..) => (1, 64 - side),
        None => (2, 0),
        Some(side) => (3, 64 - side),
    }
}

fn named(tag: &Tag, base: &Url) -> Option<Named> {
    let rel = tag.value("rel")?.to_ascii_lowercase();
    let is = |what: &str| rel.split_ascii_whitespace().any(|word| word == what);
    let is_for_a_phone = is("apple-touch-icon") || is("apple-touch-icon-precomposed");
    if !is("icon") && !is_for_a_phone {
        return None;
    }
    let has = |name: &str, word: &str| {
        let value = tag.value(name).unwrap_or_default();
        value.to_ascii_lowercase().contains(word)
    };
    let at = base.join(tag.value("href")?.trim()).ok()?;
    let is_a_drawing = has("type", "svg") || at.path().to_ascii_lowercase().ends_with(".svg");
    if is_a_drawing || has("media", "dark") {
        return None;
    }
    let sizes = tag.value("sizes").unwrap_or_default().to_ascii_lowercase();
    let sides = sizes.split_ascii_whitespace();
    let side = sides
        .filter_map(|size| size.split_once('x')?.0.parse().ok())
        .max();
    Some(Named {
        at,
        is_for_a_phone,
        side,
    })
}

struct Tag<'a> {
    name: &'a str,
    rest: &'a str,
}

impl Tag<'_> {
    fn value(&self, wanted: &str) -> Option<String> {
        let mut rest = self.rest;
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
            let end = rest.find(|c: char| c.is_ascii_whitespace() || "=/>".contains(c));
            let (name, after) = rest.split_at(end.unwrap_or(rest.len()));
            if name.is_empty() && !after.starts_with('=') {
                return None;
            }
            let after = after.trim_start();
            let Some(after) = after.strip_prefix('=') else {
                rest = after;
                continue;
            };
            let after = after.trim_start();
            let (value, next) = match after.chars().next() {
                Some(quote @ ('"' | '\'')) => after[1..].split_once(quote)?,
                _ => {
                    let end = after.find(|c: char| c.is_ascii_whitespace() || c == '>');
                    after.split_at(end.unwrap_or(after.len()))
                }
            };
            if name.eq_ignore_ascii_case(wanted) {
                return Some(value.replace("&amp;", "&").replace("&#38;", "&"));
            }
            rest = next;
        }
    }
}

fn tags(page: &str) -> impl Iterator<Item = Tag<'_>> {
    let mut rest = page;
    std::iter::from_fn(move || {
        loop {
            rest = &rest[rest.find('<')?..];
            if let Some(comment) = rest.strip_prefix(COMMENT) {
                rest = comment.split_once(COMMENT_ENDS)?.1;
                continue;
            }
            rest = &rest[1..];
            let end = rest.find(|c: char| !c.is_ascii_alphanumeric());
            let (name, after) = rest.split_at(end?);
            if name.is_empty() {
                continue;
            }
            rest = &after[end_of(after)?..];
            let rest = &after[..after.len() - rest.len()];
            return Some(Tag { name, rest });
        }
    })
}

fn end_of(tag: &str) -> Option<usize> {
    let mut quote = None;
    let mut before = '=';
    for (at, c) in tag.char_indices() {
        match quote {
            Some(open) if c == open => quote = None,
            Some(_) => {}
            None if c == '>' => return Some(at),
            None if matches!(c, '"' | '\'') && before == '=' => quote = Some(c),
            None => {}
        }
        if !c.is_ascii_whitespace() {
            before = c;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(page: &str) -> Vec<String> {
        let address = Url::parse("https://acme.dev/home/").unwrap();
        let all = icons_named(page, &address).into_iter();
        all.map(String::from).collect()
    }

    #[test]
    fn a_page_names_its_icons_the_best_one_first() {
        let page = r#"<!doctype html><html><head><title>a < b</title>
            <link rel="stylesheet" href="/a.css">
            <link rel="apple-touch-icon" sizes="180x180" href="/apple.png">
            <link rel=icon href=/plain.ico>
            <link rel="icon" sizes="16x16" href="/16.png"/>
            <LINK SIZES='32x32' REL='Shortcut Icon' HREF='/32.png'>
            <link rel="icon" sizes="192x192" href="/192.png">
            <link rel="icon" sizes="48x48 96x96" href="//cdn.acme.dev/96.png?a=1&amp;b=2">
            <link rel="icon" sizes="96x96" href="//cdn.acme.dev/96.png?a=1&b=2">
            </head>"#;
        assert_eq!(
            found(page),
            [
                "https://cdn.acme.dev/96.png?a=1&b=2",
                "https://acme.dev/192.png",
                "https://acme.dev/32.png",
                "https://acme.dev/plain.ico",
                "https://acme.dev/16.png",
                "https://acme.dev/apple.png",
            ]
        );
    }

    #[test]
    fn a_page_can_have_a_base_and_icons_that_are_no_use() {
        let page = r##"<!-- <link rel="icon" href="/old.png"> -->
            <link rel="icon" href="icon.png">
            <base href="/static/"><base href="/other/">
            <link rel="icon" type="image/svg+xml" href="/a">
            <link rel="icon" href="/b.SVG?v=2">
            <link rel="mask-icon" href="/c.png">
            <link rel="icon" media="(prefers-color-scheme: dark)" href="/d.png">
            <link rel="icon">
            <link rel="icon" href="https://[bad/">"##;
        assert_eq!(found(page), ["https://acme.dev/static/icon.png"]);
    }

    #[test]
    fn a_broken_page_ends_quietly() {
        for page in [
            "",
            "<",
            "<link",
            "<link rel=icon href=\"/a",
            "<link rel=\"icon href=/a.png>",
            "<!-- <link rel=icon href=/a>",
            "<link = = \"\" rel>",
            "é<é<link é=é>",
            "<link rel=icon\u{a0}href=/a.png>",
        ] {
            assert!(found(page).is_empty(), "{page}");
        }
        assert_eq!(found("<link rel=icon href=/a>"), ["https://acme.dev/a"]);
    }

    #[test]
    fn a_page_made_to_be_slow_ends_too() {
        for part in ["<", "<a \"", "<link rel=\"", "<!--", "<link =", "<a a=' "] {
            assert!(found(&part.repeat(256 * 1024 / part.len())).is_empty());
        }
    }
}
