use crate::project_icon::{labels, own_label, tint};
use meh_link::{
    api::{
        SpaceSummary, Spaces,
        spaces::{GLYPHS, SpaceIconOverride},
    },
    icons::Icon,
};
use meh_proto::id::SpaceId;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SpaceIcon {
    pub label: String,
    pub tint: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glyph: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<Icon>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark<'a> {
    Image(&'a Icon),
    Glyph(&'static str),
    Monogram(&'a str),
}

impl SpaceIcon {
    fn new(icon: Option<&SpaceIconOverride>, name: &str, label: String) -> Self {
        let glyph = icon.and_then(|it| it.glyph.as_deref());
        Self {
            label,
            tint: tint(icon.map(|it| &it.base), name),
            glyph: glyph.and_then(|named| GLYPHS.into_iter().find(|its| *its == named)),
            image: icon.and_then(|it| it.base.image.clone()),
        }
    }

    pub fn preview(name: &str, icon: Option<&SpaceIconOverride>) -> Self {
        let own = icon.and_then(|it| own_label(&it.base));
        let label = labels([((), name, own)]).remove(&());
        Self::new(icon, name, label.unwrap_or_default())
    }

    pub fn mark(&self) -> Mark<'_> {
        match &self.image {
            Some(image) => Mark::Image(image),
            None => self.mark_without_image(),
        }
    }

    pub fn mark_without_image(&self) -> Mark<'_> {
        match self.glyph {
            Some(glyph) => Mark::Glyph(glyph),
            None => Mark::Monogram(&self.label),
        }
    }
}

pub fn of(spaces: &Spaces, id: SpaceId) -> Option<SpaceIcon> {
    all(spaces).remove(&id)
}

pub fn all(spaces: &Spaces) -> BTreeMap<SpaceId, SpaceIcon> {
    let own = |its: &SpaceSummary| own_label(&its.icon.as_ref()?.base);
    let named = spaces
        .iter()
        .map(|(id, its)| (*id, its.name.as_str(), own(its)));
    let labels = labels(named).into_iter();
    let icon = |(id, label)| {
        let its = &spaces[&id];
        (id, SpaceIcon::new(its.icon.as_ref(), &its.name, label))
    };
    labels.map(icon).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::project_icon::{self, ProjectIcon, tint_of};
    use meh_link::shared::{Project, ProjectIconOverride};
    use meh_proto::id::{DeviceId, ProjectId, ThreadId};

    pub fn space(n: u64, name: &str) -> SpaceSummary {
        SpaceSummary {
            thread_id: ThreadId::made_at(1_000 + n),
            owner_device_id: DeviceId::made_at(1),
            name: name.into(),
            group: None,
            icon: None,
            linked_projects: Default::default(),
            inputs_rev: 1,
            has_begun: false,
            unavailable: false,
            deleting: false,
            memory_hash: None,
            files_rev: 0,
        }
    }

    fn picture() -> Icon {
        Icon {
            sum: "abc".into(),
            fades_on_dark: false,
            fades_on_light: false,
        }
    }

    #[test]
    fn a_picture_wins_over_a_glyph_and_a_glyph_over_letters() {
        let mut icon = SpaceIconOverride {
            base: ProjectIconOverride {
                label: Some("zz".into()),
                tint: Some(4),
                image: Some(picture()),
            },
            glyph: Some("rocket".into()),
        };
        let shown = SpaceIcon::preview("Home lab", Some(&icon));
        assert_eq!(shown.mark(), Mark::Image(&picture()));
        assert_eq!(shown.mark_without_image(), Mark::Glyph("rocket"));
        icon.base.image = None;
        let shown = SpaceIcon::preview("Home lab", Some(&icon));
        assert_eq!((shown.mark(), shown.tint), (Mark::Glyph("rocket"), 4));
        icon.glyph = Some("from-a-newer-gateway".into());
        let shown = SpaceIcon::preview("Home lab", Some(&icon));
        assert_eq!(shown.mark(), Mark::Monogram("ZZ"));
        let shown = SpaceIcon::preview("Home lab", None);
        assert_eq!(shown.mark(), Mark::Monogram("HL"));
        assert_eq!(shown.tint, tint_of("Home lab"));
    }

    #[test]
    fn spaces_and_projects_dont_take_letters_from_each_other() {
        let project = |name: &str| Project {
            name: name.into(),
            ..Project::default()
        };
        let projects = BTreeMap::from([(ProjectId::made_at(1), project("meh"))]);
        let before = project_icon::all(&projects);
        let spaces: Spaces = [(1, "Marketing"), (2, "Music")]
            .map(|(n, name)| (SpaceId::made_at(n), space(n, name)))
            .into();
        let icons = all(&spaces);
        let labels: Vec<_> = icons.values().map(|its| its.label.as_str()).collect();
        assert_eq!(
            labels,
            ["M", "MU"],
            "the second avoids only the first space"
        );
        assert_eq!(project_icon::all(&projects), before);
        let ProjectIcon::Monogram { label, .. } = before.values().next().unwrap() else {
            panic!("it's a project");
        };
        assert_eq!(label, "M");
    }
}
