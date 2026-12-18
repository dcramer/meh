use url::Url;

const COMMENT: &str = "<!--";
const COMMENT_ENDS: &str = "-->";
pub const HEAD_ENDS: &[u8] = b"</head";
const LONGEST_ADDRESS: usize = 2048;
const MOST_LINKS: usize = 48;
const MOST_NAMED: usize = 4;

struct Link {
    href: String,
    is_for_a_phone: bool,
    side: Option<u32>,
}

pub fn icons_named(page: &str, address: &Url) -> Vec<Url> {
    named_by(page, address, |base, href| base.join(href).ok())
}

fn named_by(
    page: &str,
    address: &Url,
    mut join: impl FnMut(&Url, &str) -> Option<Url>,
) -> Vec<Url> {
    let mut join = |base: &Url, href: &str| join(base, href).filter(is_short);
    let mut base = None;
    let mut links = vec![];
    for tag in tags(page) {
        if tag.is("base") && base.is_none() && tag.value("href").is_some() {
            base = Some(tag.address().and_then(|href| join(address, &href)));
        }
        if tag.is("link") {
            links.extend(Link::of(tag));
        }
        if links.len() == MOST_LINKS {
            break;
        }
    }
    let base = base.flatten().unwrap_or_else(|| address.clone());
    links.sort_by_key(|link| (link.is_for_a_phone, order(link.side)));
    let mut found: Vec<Url> = vec![];
    for link in links {
        let at = join(&base, link.href.trim()).filter(|at| !is_a_drawing(at));
        if let Some(at) = at.filter(|at| !found.contains(at)) {
            found.push(at);
        }
        if found.len() == MOST_NAMED {
            break;
        }
    }
    found
}

pub fn is_short(address: &Url) -> bool {
    address.as_str().len() <= LONGEST_ADDRESS
}

fn is_a_drawing(at: &Url) -> bool {
    at.path().to_ascii_lowercase().ends_with(".svg")
}

fn order(side: Option<u32>) -> (u8, u32) {
    match side {
        Some(side @ 64..) => (0, side),
        Some(side @ 32..) => (1, 64 - side),
        None => (2, 0),
        Some(side) => (3, 64 - side),
    }
}

impl Link {
    fn of(tag: Tag) -> Option<Self> {
        let rel = tag.short("rel")?;
        let is = |what: &str| {
            let mut words = rel.split_ascii_whitespace();
            words.any(|word| word.eq_ignore_ascii_case(what))
        };
        let is_for_a_phone = is("apple-touch-icon") || is("apple-touch-icon-precomposed");
        if !is("icon") && !is_for_a_phone {
            return None;
        }
        let has = |name: &str, word: &str| {
            let value = tag.short(name).unwrap_or_default();
            value.to_ascii_lowercase().contains(word)
        };
        if has("type", "svg") || has("media", "dark") {
            return None;
        }
        let sizes = tag.short("sizes").unwrap_or_default();
        let sides = sizes.split_ascii_whitespace();
        let side = sides
            .filter_map(|size| size.split_once(['x', 'X'])?.0.parse().ok())
            .max();
        Some(Self {
            href: tag.address()?,
            is_for_a_phone,
            side,
        })
    }
}

struct Tag<'a> {
    name: &'a str,
    rest: &'a str,
}

impl<'a> Tag<'a> {
    fn is(&self, name: &str) -> bool {
        self.name.eq_ignore_ascii_case(name)
    }

    fn short(&self, wanted: &str) -> Option<&'a str> {
        let value = self.value(wanted)?;
        (value.len() <= LONGEST_ADDRESS).then_some(value)
    }

    fn address(&self) -> Option<String> {
        let href = self.short("href")?;
        Some(href.replace("&amp;", "&").replace("&#38;", "&"))
    }

    fn value(&self, wanted: &str) -> Option<&'a str> {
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
                return Some(value);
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
            ]
        );
        let page = r#"<link rel="apple-touch-icon" href="/apple.png">
            <link rel="icon" sizes="16x16" href="/16.png"/>
            <link rel=icon href=/plain.ico>"#;
        let names = ["plain.ico", "16.png", "apple.png"];
        assert_eq!(
            found(page),
            names.map(|it| format!("https://acme.dev/{it}"))
        );
    }

    #[test]
    fn only_the_best_few_are_named() {
        let link = |side: usize| format!("<link rel=icon sizes={side}x{side} href=/{side}>");
        let all: String = (64..80).rev().map(link).collect();
        let best = [64, 65, 66, 67].map(|side| format!("https://acme.dev/{side}"));
        assert_eq!(found(&all), best);
    }

    #[test]
    fn an_address_that_is_too_long_is_left() {
        let long = |length: usize| "a".repeat(length - "https://acme.dev/".len());
        let fits = long(LONGEST_ADDRESS);
        let icon = format!("<link rel=icon href=/{fits}>");
        assert_eq!(found(&icon), [format!("https://acme.dev/{fits}")]);
        assert!(found(&format!("<link rel=icon href=/{fits}a>")).is_empty());
        let grows = "\u{e9}".repeat(LONGEST_ADDRESS / 4);
        assert!(found(&format!("<link rel=icon href=/{grows}>")).is_empty());
        let far = long(LONGEST_ADDRESS + 1);
        let page = format!("<base href=/{far}/><base href=/b/><link rel=icon href=c>");
        assert_eq!(found(&page), ["https://acme.dev/home/c"]);
        let page = format!("<base href=/{fits}><link rel=icon href=c>");
        assert_eq!(found(&page), ["https://acme.dev/c"]);
    }

    #[test]
    fn a_page_full_of_icons_is_little_work() {
        let address = Url::parse("https://acme.dev/").unwrap();
        for base in [2000, 8 * 1024, 32 * 1024, 128 * 1024] {
            let mut page = format!("<base href=\"/{}/\">", "a".repeat(base));
            for at in 0.. {
                let link = format!("<link rel=icon href={at}>");
                if page.len() + link.len() > 255 * 1024 {
                    break;
                }
                page.push_str(&link);
            }
            let (mut joined, mut copied) = (0, 0);
            let found = named_by(&page, &address, |base, href| {
                joined += 1;
                copied += base.as_str().len() + href.len();
                base.join(href).ok()
            });
            assert_eq!(found.len(), MOST_NAMED);
            assert!(joined <= 1 + MOST_LINKS, "{joined} for {base}");
            assert!(
                copied <= joined * 2 * LONGEST_ADDRESS,
                "{copied} for {base}"
            );
        }
        let broken = "<link rel=icon href=https://[>".repeat(8000);
        let mut joined = 0;
        named_by(&broken, &address, |base, href| {
            joined += 1;
            base.join(href).ok()
        });
        assert_eq!(joined, MOST_LINKS);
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
