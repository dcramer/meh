use crate::tabs::{Key, address, local_port, read_url};
use meh_link::{api::Index, pairing::DeviceKind, shared::State};
use meh_proto::id::{DeviceId, ThreadId};
use std::collections::BTreeSet;

const DOMAIN: &str = ".meh.localhost";
const LONGEST_LABEL: usize = 63;
const UNNAMED: &str = "device";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalHost {
    label: String,
}

impl LocalHost {
    pub fn of(state: &State, device: DeviceId) -> Option<Self> {
        let mut given = BTreeSet::new();
        for (id, its) in &state.devices {
            if its.kind != DeviceKind::Computer {
                continue;
            }
            let label = unique(&label(&its.name), &given);
            if *id == device {
                return Some(Self { label });
            }
            given.insert(label);
        }
        None
    }

    pub fn of_thread(index: &Index, thread: ThreadId) -> Option<Self> {
        Self::of(&index.state, index.threads.get(&thread)?.worker)
    }

    pub fn name(&self) -> String {
        format!("{}{DOMAIN}", self.label)
    }

    pub fn url(&self, url: &str) -> String {
        match (local_port(url), rest(url)) {
            (Some(port), Some(rest)) => format!("http://{}:{port}{rest}", self.name()),
            _ => url.to_owned(),
        }
    }

    pub fn address(&self, url: &str) -> String {
        address(&self.url(url)).to_owned()
    }

    pub fn short_address(&self, url: &str) -> String {
        match (local_port(url), rest(url)) {
            (Some(port), Some(rest)) => address(&format!("{}:{port}{rest}", self.label)).to_owned(),
            _ => address(url).to_owned(),
        }
    }

    pub fn read_url(&self, typed: &str) -> Option<String> {
        let typed = typed.trim();
        let bare = typed.strip_prefix("http://").unwrap_or(typed);
        let end = bare.find([':', '/', '?', '#']).unwrap_or(bare.len());
        let (host, rest) = bare.split_at(end);
        if host.eq_ignore_ascii_case(&self.name()) {
            return read_url(&format!("http://localhost{rest}"));
        }
        read_url(typed)
    }
}

pub fn shown_text(host: Option<&LocalHost>, key: &Key, text: &str) -> String {
    match (host, key) {
        (Some(host), Key::Page(url)) if text == address(url) => host.short_address(url),
        _ => text.to_owned(),
    }
}

fn rest(url: &str) -> Option<&str> {
    let bare = url.strip_prefix("http://")?;
    Some(&bare[bare.find(['/', '?', '#']).unwrap_or(bare.len())..])
}

fn label(name: &str) -> String {
    let mut label = String::new();
    for c in name.chars().filter(|c| !matches!(c, '\'' | '’')) {
        if c.is_ascii_alphanumeric() {
            label.push(c.to_ascii_lowercase());
        } else if !label.is_empty() && !label.ends_with('-') {
            label.push('-');
        }
    }
    shortened(&label, LONGEST_LABEL)
}

fn shortened(label: &str, longest: usize) -> String {
    let label = label[..label.len().min(longest)].trim_end_matches('-');
    if label.is_empty() { UNNAMED } else { label }.to_owned()
}

fn unique(label: &str, given: &BTreeSet<String>) -> String {
    let numbered = (2..).map(|number| {
        let suffix = format!("-{number}");
        shortened(label, LONGEST_LABEL - suffix.len()) + &suffix
    });
    let mut all = std::iter::once(label.to_owned()).chain(numbered);
    all.find(|its| !given.contains(its)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(label: &str) -> LocalHost {
        LocalHost {
            label: label.to_owned(),
        }
    }

    #[test]
    fn a_device_name_becomes_one_dns_label() {
        for (name, its) in [
            ("atlas", "atlas"),
            ("David's MacBook Pro", "davids-macbook-pro"),
            ("  WSL / Ubuntu 24.04  ", "wsl-ubuntu-24-04"),
            ("Компьютер", "device"),
            ("", "device"),
        ] {
            assert_eq!(label(name), its, "{name}");
        }
        assert_eq!(label(&"a".repeat(80)).len(), LONGEST_LABEL);
    }

    #[test]
    fn no_two_devices_share_a_name() {
        let mut given = BTreeSet::new();
        for its in ["desk", "desk-2", "desk-3"] {
            let label = unique("desk", &given);
            assert_eq!(label, its);
            given.insert(label);
        }
        assert_eq!(unique("desk-2", &given), "desk-2-2");
        let long = "a".repeat(LONGEST_LABEL);
        let second = unique(&long, &BTreeSet::from([long.clone()]));
        assert!(second.len() == LONGEST_LABEL && second.ends_with("-2"));
    }

    #[test]
    fn a_local_page_shows_the_device_it_is_on() {
        let atlas = host("atlas");
        for (url, full, short) in [
            (
                "http://localhost:5173/",
                "atlas.meh.localhost:5173",
                "atlas:5173",
            ),
            (
                "http://127.0.0.1:5173/a?b#c",
                "atlas.meh.localhost:5173/a?b#c",
                "atlas:5173/a?b#c",
            ),
            ("https://acme.dev/docs/", "acme.dev/docs", "acme.dev/docs"),
        ] {
            assert_eq!(atlas.address(url), full);
            assert_eq!(atlas.short_address(url), short);
        }
    }

    #[test]
    fn only_an_untitled_page_goes_by_its_device() {
        let (atlas, url) = (host("atlas"), "http://localhost:5173/");
        let key = Key::Page(url.to_owned());
        let shows = |key, text| shown_text(Some(&atlas), key, text);
        assert_eq!(shows(&key, "localhost:5173"), "atlas:5173");
        assert_eq!(shows(&key, "Docs"), "Docs");
        assert_eq!(shows(&Key::Things, "localhost:5173"), "localhost:5173");
        assert_eq!(shown_text(None, &key, "localhost:5173"), "localhost:5173");
    }

    #[test]
    fn what_is_typed_with_the_name_is_the_local_page() {
        let atlas = host("atlas");
        for typed in [
            "atlas.meh.localhost:5173/a",
            "http://Atlas.meh.localhost:5173/a",
            "localhost:5173/a",
            "5173/a",
        ] {
            let url = atlas.read_url(typed);
            assert_eq!(url.as_deref(), Some("http://localhost:5173/a"), "{typed}");
        }
        let other = atlas.read_url("http://desk.meh.localhost:5173/");
        assert_eq!(local_port(&other.unwrap()), None);
    }
}
