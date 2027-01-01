use meh_client::{project_icon, pull_request::Together, space_icon::SpaceIcon};
use meh_link::icons::Icon;
use meh_phone_api::{ProjectIcon, ProjectImage, PullRequests};

fn tile(label: &str, tint: u8, glyph: Option<&str>, image: Option<&Icon>) -> ProjectIcon {
    ProjectIcon::Tile {
        label: label.to_owned(),
        tint,
        glyph: glyph.map(str::to_owned),
        image: image.map(|its| ProjectImage {
            sum: its.sum.clone(),
            fades_on_dark: its.fades_on_dark,
            fades_on_light: its.fades_on_light,
        }),
    }
}

pub fn of_project(icon: &project_icon::ProjectIcon) -> ProjectIcon {
    match icon {
        project_icon::ProjectIcon::Monogram {
            label,
            tint,
            image,
            glyph,
        } => tile(label, *tint, *glyph, image.as_ref()),
        project_icon::ProjectIcon::Chat => ProjectIcon::Chat,
    }
}

pub fn of_space(icon: &SpaceIcon) -> ProjectIcon {
    tile(&icon.label, icon.tint, icon.glyph, icon.image.as_ref())
}

pub fn of_pull_requests(all: Together) -> PullRequests {
    PullRequests {
        icon: all.icon.to_owned(),
        tone: all.tone,
        words: all.words,
        says: all.says,
        each: all.each,
    }
}
