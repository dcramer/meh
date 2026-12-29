use super::{command::is_a_path, program::is_exact_version};
use crate::system::System;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

const SYSTEM: &str = "${SYSTEM}";
const VERSION: &str = "${VERSION}";
const LONGEST: usize = 200;
const MEHS_OWN: &str = "program";
const REGISTRY: &str = "https://registry.npmjs.org";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(rename = "FileInside"))]
pub enum Inside {
    OnEach(String),
    By(BTreeMap<String, String>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AtNpm {
    #[serde(rename = "npm")]
    named: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<Inside>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NpmPackage {
    pub name: String,
    before: String,
    after: String,
}

impl NpmPackage {
    pub fn at(&self, version: &str) -> String {
        format!("{}{version}{}", self.before, self.after)
    }

    pub fn version_in<'v>(&self, its: &'v str) -> Option<&'v str> {
        its.strip_prefix(&*self.before)?.strip_suffix(&*self.after)
    }
}

fn is_a_package(name: &str) -> bool {
    let is_fine = |byte: u8| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_' | b'.')
    };
    let is_a_part = |part: &str| {
        part.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && part.bytes().all(is_fine)
    };
    match name.strip_prefix('@').map(|its| its.split_once('/')) {
        Some(Some((scope, name))) => is_a_part(scope) && is_a_part(name),
        Some(None) => false,
        None => is_a_part(name),
    }
}

impl AtNpm {
    pub(super) fn new(named: String, file: Option<Inside>) -> Self {
        Self { named, file }
    }

    pub fn is_made_for_a_system(&self) -> bool {
        self.named.contains(SYSTEM)
    }

    pub fn package(&self, system: System) -> Option<NpmPackage> {
        self.is_there_for(system).then(|| self.read(system))?
    }

    pub fn packages(&self) -> Vec<NpmPackage> {
        let all = System::ALL.into_iter().filter_map(|its| self.package(its));
        let mut packages: Vec<NpmPackage> = vec![];
        for its in all {
            if !packages.contains(&its) {
                packages.push(its);
            }
        }
        packages
    }

    pub fn file(&self, system: System) -> Option<&str> {
        match self.file.as_ref()? {
            Inside::OnEach(file) => Some(file),
            Inside::By(all) => all.get(system.name()).map(String::as_str),
        }
    }

    fn files(&self) -> impl Iterator<Item = &String> {
        let (each, by) = match &self.file {
            Some(Inside::OnEach(file)) => (Some(file), None),
            Some(Inside::By(all)) => (None, Some(all.values())),
            None => (None, None),
        };
        each.into_iter().chain(by.into_iter().flatten())
    }

    pub(super) fn uses_brotli(&self) -> bool {
        self.files().any(|file| file.ends_with(".br"))
    }

    fn is_there_for(&self, system: System) -> bool {
        !self.is_made_for_a_system() || self.file(system).is_some()
    }

    fn read(&self, system: System) -> Option<NpmPackage> {
        let named = self.named.replace(SYSTEM, system.name());
        let (scope, rest) = named.split_at(usize::from(named.starts_with('@')));
        let (name, version) = rest.split_once('@').unwrap_or((rest, VERSION));
        let (before, after) = version.split_once(VERSION)?;
        Some(NpmPackage {
            name: format!("{scope}{name}"),
            before: before.to_owned(),
            after: after.to_owned(),
        })
    }

    pub(super) fn as_before_npm(&self, since: &str) -> Value {
        let all = System::ALL.into_iter().filter_map(|system| {
            let its = self.package(system)?;
            let short = its.name.rsplit('/').next()?;
            let (name, version) = (&its.name, its.at(since));
            let its = json!({"url": format!("{REGISTRY}/{name}/-/{short}-{version}.tgz"),
                "sha256": "0".repeat(64),
                "file": format!("package/{}", self.file(system).unwrap_or(short))});
            Some((system.name().to_owned(), its))
        });
        json!({"version": since, "get": all.collect::<Map<_, _>>()})
    }

    pub(super) fn is_whole(&self, since: &str) -> Result<(), String> {
        if !is_exact_version(since) {
            return Err("since needs an exact version, such as 1.2.3".to_owned());
        }
        let is_named = self.named.len() <= LONGEST
            && System::ALL.into_iter().all(|system| {
                let its = self.read(system);
                its.is_some_and(|its| is_a_package(&its.name) && is_exact_version(&its.at(since)))
            });
        if !is_named {
            return Err(format!(
                "npm needs the name of a package, such as @acme/agent or @acme/agent-{SYSTEM}, \
                 and never a version of its own"
            ));
        }
        if self
            .files()
            .any(|file| file == MEHS_OWN || file.strip_suffix(".br") == Some(MEHS_OWN))
        {
            return Err(format!("file can't be {MEHS_OWN}: meh keeps one there"));
        }
        if self
            .files()
            .any(|file| file == ".br" || file.ends_with("/.br"))
        {
            return Err("file isn't a path in its package".to_owned());
        }
        match (&self.file, self.is_made_for_a_system()) {
            (None, false) => Ok(()),
            (None, true) => Err(format!("a package for {SYSTEM} needs file, its program")),
            (Some(_), false) => Err(format!(
                "file is only for a package for {SYSTEM}. Another one starts as npm says"
            )),
            (Some(Inside::OnEach(file)), true) if is_a_path(file) => Ok(()),
            (Some(Inside::By(all)), true)
                if !all.is_empty()
                    && all.iter().all(|(system, file)| {
                        System::named(system).is_some() && is_a_path(file)
                    }) =>
            {
                Ok(())
            }
            (Some(_), true) => Err("file isn't a path in its package".to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(named: &str, file: Option<Inside>) -> Result<AtNpm, String> {
        let its = AtNpm::new(named.to_owned(), file);
        its.is_whole("1.2.0").map(|()| its)
    }

    fn on_each() -> Option<Inside> {
        Some(Inside::OnEach("bin/acme".to_owned()))
    }

    #[test]
    fn it_names_a_package_as_npm_does() {
        let on = System::LinuxX64;
        for (named, file, name, version) in [
            ("acme", None, "acme", "1.2.0"),
            ("@acme/agent", None, "@acme/agent", "1.2.0"),
            (
                "@acme/agent-${SYSTEM}",
                on_each(),
                "@acme/agent-linux-x64",
                "1.2.0",
            ),
            (
                "@acme/agent@${VERSION}-${SYSTEM}",
                on_each(),
                "@acme/agent",
                "1.2.0-linux-x64",
            ),
        ] {
            let its = at(named, file).unwrap();
            let package = its.package(on).unwrap();
            assert_eq!((&*package.name, &*package.at("1.2.0")), (name, version));
            assert_eq!(package.version_in(version), Some("1.2.0"));
            let all = if its.is_made_for_a_system() { 4 } else { 1 };
            assert_eq!(its.packages().len(), all, "{named}");
        }
        let only = [("linux-x64".to_owned(), "acme".to_owned())].into();
        let its = at("acme-${SYSTEM}", Some(Inside::By(only))).unwrap();
        assert!(its.package(System::DarwinX64).is_none());
        assert_eq!((its.packages().len(), its.file(on)), (1, Some("acme")));
    }

    #[test]
    fn it_never_names_a_version_or_anything_else() {
        for named in [
            "",
            "@acme",
            "Acme",
            "../acme",
            "acme/agent",
            "acme@1.2.0",
            "acme@latest",
            "acme@^${VERSION}",
            "acme@npm:other@${VERSION}",
            "acme@${VERSION}${VERSION}",
            "https://acme.dev/a.tgz",
            "git+https://acme.dev/a",
            "file:../acme",
            "acme --ignore-scripts=false",
            "--registry=https://acme.dev",
            "acme-${HOME}",
        ] {
            let why = at(named, None).unwrap_err();
            assert!(why.contains("name of a package"), "{named}: {why}");
        }
        let path = |file: &str| Some(Inside::OnEach(file.to_owned()));
        let by = |system: &str| Some(Inside::By([(system.to_owned(), "a".to_owned())].into()));
        for (named, file, why) in [
            ("acme-${SYSTEM}", None, "needs file"),
            ("acme", path("a"), "only for a package for"),
            ("acme-${SYSTEM}", path("program"), "can't be program"),
            ("acme-${SYSTEM}", path("program.br"), "can't be program"),
            ("acme-${SYSTEM}", path(".br"), "isn't a path"),
            ("acme-${SYSTEM}", path("bin/.br"), "isn't a path"),
            ("acme-${SYSTEM}", path("../a"), "isn't a path"),
            ("acme-${SYSTEM}", by("windows-x64"), "isn't a path"),
            (
                "acme-${SYSTEM}",
                Some(Inside::By([].into())),
                "isn't a path",
            ),
        ] {
            let refused = at(named, file).unwrap_err();
            assert!(refused.contains(why), "{named}: {refused}");
        }
        let its = AtNpm::new("acme".to_owned(), None);
        assert!(its.is_whole("latest").unwrap_err().contains("exact"));
    }
}
