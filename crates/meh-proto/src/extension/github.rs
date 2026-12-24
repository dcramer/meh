use super::{command::is_a_path, program::is_exact_version};
use crate::system::System;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const SITE: &str = "https://github.com/";
const DOWNLOADS: &str = "/releases/download/";
const VERSION: &str = "${VERSION}";
const LONGEST: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtGitHub {
    #[serde(rename = "github")]
    repository: String,
    file: BTreeMap<String, String>,
}

fn is_a_repository(name: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.');
    let is_a_part = |part: &str| {
        let is_a_place = part.bytes().all(|byte| byte == b'.');
        (1..=LONGEST).contains(&part.len()) && !is_a_place && part.bytes().all(is_fine)
    };
    let parts = name.split_once('/');
    parts.is_some_and(|(owner, name)| is_a_part(owner) && is_a_part(name))
}

fn is_a_file(name: &str) -> bool {
    let named = name.replace(VERSION, "1.2.3");
    is_a_path(&named) && !named.contains('/')
}

impl AtGitHub {
    pub(super) fn new(repository: String, file: BTreeMap<String, String>) -> Self {
        Self { repository, file }
    }

    pub(super) fn is_whole(&self, since: &str) -> Result<(), String> {
        if version_of(since) != Some(since) {
            return Err("since needs an exact version, such as 1.2.3".to_owned());
        }
        if !is_a_repository(&self.repository) {
            return Err("github needs a repository, such as acme/cli".to_owned());
        }
        let mut all = self.file.iter();
        let are_files =
            all.all(|(system, name)| System::named(system).is_some() && is_a_file(name));
        (are_files && !self.file.is_empty())
            .then_some(())
            .ok_or_else(|| {
                "file needs the name of a release's file for each system, such as \
                 {\"linux-x64\": \"acme-${VERSION}-linux.tar.gz\"}"
                    .to_owned()
            })
    }

    pub fn repository(&self) -> &str {
        &self.repository
    }

    pub fn is_there_for(&self, system: System) -> bool {
        self.file.contains_key(system.name())
    }

    pub fn files(&self, version: &str) -> impl Iterator<Item = (&str, String)> {
        let all = self.file.iter();
        all.map(move |(system, name)| (system.as_str(), name.replace(VERSION, version)))
    }

    pub fn has(&self, url: &str) -> bool {
        let its = url
            .strip_prefix(SITE)
            .and_then(|its| its.strip_prefix(&*self.repository));
        its.is_some_and(|its| its.starts_with(DOWNLOADS))
    }
}

pub fn version_of(tag: &str) -> Option<&str> {
    let is_part_of_it = |c: char| c.is_ascii_digit() || c == '.';
    let mut all = tag.rsplit(|c| !is_part_of_it(c));
    let its = all.next().filter(|its| is_exact_version(its))?;
    (!all.any(is_exact_version)).then_some(its)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_what_a_tag_ends_with() {
        for (tag, version) in [
            ("v2.108.0", Some("2.108.0")),
            ("cli@4.9.0", Some("4.9.0")),
            ("16.0.0", Some("16.0.0")),
            ("acme2-1.0.0", Some("1.0.0")),
            ("v2.108.0-rc.1", None),
            ("v2.108.0-2026.12.23", None),
            ("v2.108.0+2.109.0", None),
            ("nightly", None),
            ("v2", None),
            ("", None),
        ] {
            assert_eq!(version_of(tag), version, "{tag}");
        }
    }

    #[test]
    fn it_names_a_repository_and_a_file_for_each_system() {
        let at = |repository: &str, system: &str, file: &str| {
            let file = [(system.to_owned(), file.to_owned())].into();
            let its = AtGitHub::new(repository.to_owned(), file);
            its.is_whole("1.2.0").map(|()| its)
        };
        let linux = "linux-x64";
        let its = at("acme/cli", linux, "acme_${VERSION}_linux.tar.gz").unwrap();
        let files: Vec<_> = its.files("1.3.0").collect();
        assert_eq!(files, [(linux, "acme_1.3.0_linux.tar.gz".to_owned())]);
        assert!(its.has("https://github.com/acme/cli/releases/download/v1.3.0/a"));
        for elsewhere in [
            "https://github.com/acme/cli-2/releases/download/v1.3.0/a",
            "https://github.com/evil/cli/releases/download/v1.3.0/a",
            "https://acme.dev/acme/cli/releases/download/v1.3.0/a",
        ] {
            assert!(!its.has(elsewhere), "{elsewhere}");
        }
        for repository in ["", "acme", "acme/cli/x", "../cli", "acme/cli?a", "acme/"] {
            let refused = at(repository, linux, "a").unwrap_err();
            assert!(refused.contains("a repository"), "{repository}");
        }
        for (system, file) in [
            ("windows-x64", "a"),
            (linux, "a/b"),
            (linux, "../a"),
            (linux, "a-${ARCH}"),
            (linux, ""),
        ] {
            let refused = at("acme/cli", system, file).unwrap_err();
            assert!(refused.contains("for each system"), "{system} {file}");
        }
        let nowhere = AtGitHub::new("acme/cli".to_owned(), BTreeMap::new());
        assert!(nowhere.is_whole("1.2.0").is_err());
        for since in ["latest", "2.4.1+build.7", "2.4.1-rc.1", "v2.4.1"] {
            assert!(
                its.is_whole(since).unwrap_err().contains("exact"),
                "{since}"
            );
        }
    }
}
