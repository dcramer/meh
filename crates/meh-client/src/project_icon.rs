use meh_link::{
    icons::{GLYPHS, Icon, IconOverride},
    shared::Project,
};
use meh_proto::{id::ProjectId, thread::ThreadTarget};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const PROJECT_TINT_COUNT: u8 = 6;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(rename = "ProjectIcon"))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProjectIcon {
    Monogram {
        label: String,
        tint: u8,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        image: Option<Icon>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        glyph: Option<&'static str>,
    },
    Chat,
}

impl ProjectIcon {
    pub fn fallback(name: &str) -> Self {
        Self::Monogram {
            label: "?".to_owned(),
            tint: tint_of(name),
            image: None,
            glyph: None,
        }
    }

    fn monogram(label: String, project: &Project) -> Self {
        let icon = project.icon.as_ref();
        Self::Monogram {
            label,
            tint: tint(icon, &project.name),
            image: icon.and_then(|it| it.image.clone()),
            glyph: glyph(icon),
        }
    }

    pub fn for_project(project: &Project) -> Self {
        let tokens = tokenize(&project.name);
        let label = custom_label(project).unwrap_or_else(|| primary_label(&tokens, &project.name));
        Self::monogram(label, project)
    }
}

pub(crate) fn glyph(icon: Option<&IconOverride>) -> Option<&'static str> {
    let named = icon?.glyph.as_deref()?;
    GLYPHS.iter().copied().find(|its| *its == named)
}

fn custom_label(project: &Project) -> Option<String> {
    own_label(project.icon.as_ref()?)
}

pub(crate) fn own_label(icon: &IconOverride) -> Option<String> {
    let raw = icon.label.as_deref()?.trim();
    if raw.is_empty() {
        return None;
    }
    let upper: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .flat_map(char::to_uppercase)
        .take(2)
        .collect();
    (!upper.is_empty()).then_some(upper)
}

pub fn of(projects: &BTreeMap<ProjectId, Project>, id: ProjectId) -> Option<ProjectIcon> {
    all(projects).remove(&id)
}

pub fn of_target(
    projects: &BTreeMap<ProjectId, Project>,
    target: impl Into<ThreadTarget>,
) -> Option<ProjectIcon> {
    match target.into() {
        ThreadTarget::Project(id) => of(projects, id),
        ThreadTarget::Chat(_) => Some(ProjectIcon::Chat),
        ThreadTarget::Space(_) => None,
    }
}

pub fn all(projects: &BTreeMap<ProjectId, Project>) -> BTreeMap<ProjectId, ProjectIcon> {
    let named = projects.iter();
    let named = named.map(|(id, its)| (*id, its.name.as_str(), custom_label(its)));
    let mut labels = labels(named);
    let icon = |(id, project): (&ProjectId, &Project)| {
        let label = labels.remove(id).unwrap_or_default();
        (*id, ProjectIcon::monogram(label, project))
    };
    projects.iter().map(icon).collect()
}

pub(crate) fn labels<'a, K: Ord>(
    named: impl IntoIterator<Item = (K, &'a str, Option<String>)>,
) -> BTreeMap<K, String> {
    let named: Vec<_> = named.into_iter().collect();
    let mut used: BTreeSet<_> = named.iter().filter_map(|(.., own)| own.clone()).collect();
    let label = |(id, name, own): (K, &str, Option<String>)| {
        if let Some(own) = own {
            return (id, own);
        }
        let tokens = tokenize(name);
        let mut label = primary_label(&tokens, name);
        if used.contains(&label)
            && let Some(alt) = fallback_label(&tokens)
            && !used.contains(&alt)
        {
            label = alt;
        }
        used.insert(label.clone());
        (id, label)
    };
    named.into_iter().map(label).collect()
}

pub(crate) fn tint(icon: Option<&IconOverride>, name: &str) -> u8 {
    let picked = icon.and_then(|it| it.tint);
    picked.map_or_else(|| tint_of(name), |tint| tint % PROJECT_TINT_COUNT)
}

pub fn tint_of(name: &str) -> u8 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in name.trim().to_lowercase().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    (hash % u64::from(PROJECT_TINT_COUNT)) as u8
}

fn tokenize(name: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    for part in name.split(|c: char| !c.is_alphanumeric()) {
        if part.is_empty() {
            continue;
        }
        let mut current = String::new();
        let mut prev_lower = false;
        for ch in part.chars() {
            if ch.is_uppercase() && prev_lower && !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            prev_lower = ch.is_lowercase();
            current.push(ch);
        }
        if !current.is_empty() {
            tokens.push(current);
        }
    }
    let alpha: Vec<_> = tokens
        .iter()
        .filter(|token| token.chars().any(char::is_alphabetic))
        .cloned()
        .collect();
    if alpha.is_empty() { tokens } else { alpha }
}

fn first_upper(token: &str) -> Option<char> {
    token
        .chars()
        .find(|c| c.is_alphanumeric())
        .and_then(|c| c.to_uppercase().next())
}

fn first_two_upper(token: &str) -> Option<String> {
    let mut chars = token
        .chars()
        .filter(|c| c.is_alphanumeric())
        .filter_map(|c| c.to_uppercase().next());
    let first = chars.next()?;
    let second = chars.next()?;
    Some(format!("{first}{second}"))
}

fn primary_label(tokens: &[String], raw: &str) -> String {
    if tokens.len() >= 2
        && let (Some(a), Some(b)) = (first_upper(&tokens[0]), first_upper(&tokens[1]))
    {
        return format!("{a}{b}");
    }
    if let Some(first) = tokens.first().and_then(|token| first_upper(token)) {
        return first.to_string();
    }
    first_upper(raw)
        .map(|c| c.to_string())
        .unwrap_or_else(|| "?".to_owned())
}

fn fallback_label(tokens: &[String]) -> Option<String> {
    tokens.first().and_then(|token| first_two_upper(token))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str) -> Project {
        Project {
            name: name.into(),
            ..Project::default()
        }
    }

    #[test]
    fn monograms_follow_compound_single_and_numeric_rules() {
        let label = |name| match ProjectIcon::for_project(&project(name)) {
            ProjectIcon::Monogram { label, .. } => label,
            ProjectIcon::Chat => panic!("unexpected chat"),
        };
        assert_eq!(label("meh"), "M");
        assert_eq!(label("dasengine"), "D");
        assert_eq!(label("pine-street"), "PS");
        assert_eq!(label("api_server"), "AS");
        assert_eq!(label("mobileKit"), "MK");
        assert_eq!(label("sentry-12-26"), "S");
    }

    #[test]
    fn collisions_expand_later_projects_without_digits() {
        let mut projects = BTreeMap::new();
        let (p1, p2, p3, p4) = (
            ProjectId::made_at(1),
            ProjectId::made_at(2),
            ProjectId::made_at(3),
            ProjectId::made_at(4),
        );
        projects.insert(p1, project("meh"));
        projects.insert(p2, project("metrics"));
        projects.insert(p3, project("metrics-api"));
        projects.insert(p4, project("my-app"));
        let icons = all(&projects);
        let code = |id| match &icons[&id] {
            ProjectIcon::Monogram { label, .. } => label.as_str(),
            ProjectIcon::Chat => "CHAT",
        };
        assert_eq!(code(p1), "M");
        assert_eq!(code(p2), "ME");
        assert_eq!(code(p3), "MA");
        assert_eq!(code(p4), "MY");
    }

    #[test]
    fn a_glyph_this_version_has_is_drawn_and_any_other_leaves_the_letters() {
        let drawn = |glyph: &str| {
            let icon = Some(IconOverride {
                glyph: Some(glyph.into()),
                ..IconOverride::default()
            });
            let its = project("meh");
            match ProjectIcon::for_project(&Project { icon, ..its }) {
                ProjectIcon::Monogram { label, glyph, .. } => (label, glyph),
                ProjectIcon::Chat => panic!("unexpected chat"),
            }
        };
        assert_eq!(drawn("rocket"), ("M".to_owned(), Some("rocket")));
        assert_eq!(drawn("skull"), ("M".to_owned(), None));
    }

    #[test]
    fn tint_is_deterministic_and_in_range() {
        for name in [
            "meh",
            "api-server",
            "pine-street",
            "dasengine",
            "sentry-12-26",
        ] {
            let tint = tint_of(name);
            assert!(tint < PROJECT_TINT_COUNT);
            assert_eq!(tint, tint_of(&name.to_uppercase()));
        }
    }

    #[test]
    fn custom_icon_override_sets_label_and_tint_and_avoids_collisions() {
        let mut projects = BTreeMap::new();
        let (p1, p2) = (ProjectId::made_at(1), ProjectId::made_at(2));
        projects.insert(p1, project("metrics"));
        projects.insert(
            p2,
            Project {
                name: "other".into(),
                icon: Some(meh_link::icons::IconOverride {
                    label: Some("m".into()),
                    tint: Some(4),
                    ..IconOverride::default()
                }),
                ..Project::default()
            },
        );
        let icons = all(&projects);
        assert_eq!(
            icons[&p2],
            ProjectIcon::Monogram {
                label: "M".into(),
                tint: 4,
                image: None,
                glyph: None
            }
        );
        assert_eq!(
            icons[&p1],
            ProjectIcon::Monogram {
                label: "ME".into(),
                tint: tint_of("metrics"),
                image: None,
                glyph: None
            }
        );
    }
}
