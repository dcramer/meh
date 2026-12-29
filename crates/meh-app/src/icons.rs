use crate::{app_state::AppState, motion};
use gpui_kit::*;
use meh_client::link::Link;
use meh_link::{api::icons::LookForIcons, client::ClientError, icons::Icon};
use std::{
    collections::{BTreeSet, HashMap},
    io::Read as _,
    path::Path,
    sync::Arc,
    time::Instant,
};

const LARGEST_ICON_UPLOAD: u64 = 1024 * 1024;

pub fn read_icon_upload(path: &Path) -> Result<Vec<u8>, String> {
    let file = std::fs::File::open(path).map_err(|_| "Couldn't open that file.".to_owned())?;
    let mut bytes = Vec::new();
    file.take(LARGEST_ICON_UPLOAD + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Couldn't read that file.".to_owned())?;
    match bytes.len() as u64 > LARGEST_ICON_UPLOAD {
        true => Err("That image is too large (1 MB max).".to_owned()),
        false => Ok(bytes),
    }
}

#[derive(Clone)]
pub struct Picture {
    pub image: Arc<RenderImage>,
    pub is: Icon,
    came: Instant,
}

#[derive(Default)]
pub struct Icons {
    here: HashMap<String, Picture>,
    coming: BTreeSet<String>,
    generation: u64,
    rev: u64,
}

impl Icons {
    pub fn reset_in_flight(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.coming.clear();
    }

    pub fn rev(&self) -> u64 {
        self.rev
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn mark_in_flight_for_test(&mut self, sum: &str) {
        self.coming.insert(sum.to_owned());
    }
}

impl Picture {
    pub fn just_came(&self, cx: &App) -> bool {
        self.came.elapsed() < motion::paced(motion::QUICK, cx)
    }

    pub fn fades(&self, is_dark: bool) -> bool {
        match is_dark {
            true => self.is.fades_on_dark,
            false => self.is.fades_on_light,
        }
    }
}

impl AppState {
    pub fn icon(&self, site: Option<&String>) -> Option<Picture> {
        let icon = self.index.icons.get(site?)?;
        self.icons.here.get(&icon.sum).cloned()
    }

    pub fn icon_by_sum(&self, sum: &str) -> Option<Picture> {
        self.icons.here.get(sum).cloned()
    }

    pub fn icons_rev(&self) -> u64 {
        self.icons.rev()
    }

    pub fn look_for_icons(&mut self, cx: &mut Context<Self>) {
        self.board.says(LookForIcons {});
        self.bring_icons(cx);
    }

    fn wanted_icons(&self) -> HashMap<String, Icon> {
        let project_icons = self
            .index
            .state
            .projects
            .values()
            .filter_map(|project| project.icon.as_ref()?.image.as_ref());
        let space_icons = self
            .index
            .spaces
            .iter()
            .filter(|(id, _)| meh_client::spaces::is_shown(&self.index, (**id).into()))
            .filter_map(|(_, space)| space.icon.as_ref()?.base.image.as_ref());
        let icons = self.index.icons.values();
        let icons = icons.chain(project_icons).chain(space_icons);
        icons.map(|it| (it.sum.clone(), it.clone())).collect()
    }

    pub fn bring_icons(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let wanted = self.wanted_icons();
        let gone: Vec<_> = self
            .icons
            .here
            .extract_if(|sum, _| !wanted.contains_key(sum))
            .collect();
        if !gone.is_empty() {
            self.icons.rev = self.icons.rev.wrapping_add(1);
        }
        for (_, picture) in gone {
            cx.drop_image(picture.image, None);
        }
        self.icons.coming.retain(|sum| wanted.contains_key(sum));
        let generation = self.icons.generation;
        for (sum, icon) in wanted {
            if !self.icons.here.contains_key(&sum) && self.icons.coming.insert(sum) {
                self.bring_icon(&link, icon, generation, cx);
            }
        }
    }

    fn bring_icon(&self, link: &Link, is: Icon, generation: u64, cx: &Context<Self>) {
        let asked = self.copies.icon(link, is.sum.clone());
        let renderer = cx.svg_renderer();
        let bringing = cx.background_spawn(async move {
            let png = asked.await?;
            let image = Image::from_bytes(ImageFormat::Png, png).to_image_data(renderer);
            image.map_err(|error| ClientError::Unreadable(error.to_string()))
        });
        cx.spawn(async move |hub, cx| {
            let image = bringing.await;
            let _ = hub.update(cx, |hub, cx| {
                if hub.icons.generation != generation {
                    if let Ok(image) = image {
                        cx.drop_image(image, None);
                    }
                    return;
                }
                hub.icons.coming.remove(&is.sum);
                let Ok(image) = image else { return };
                if hub.icons.here.contains_key(&is.sum) || !hub.wanted_icons().contains_key(&is.sum)
                {
                    cx.drop_image(image, None);
                    return;
                }
                let came = Instant::now();
                let picture = Picture { image, is, came };
                hub.icons.here.insert(picture.is.sum.clone(), picture);
                hub.icons.rev = hub.icons.rev.wrapping_add(1);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn forget_icons(&mut self, cx: &mut Context<Self>) {
        let had_any = !self.icons.here.is_empty();
        for (_, picture) in self.icons.here.drain() {
            cx.drop_image(picture.image, None);
        }
        if had_any {
            self.icons.rev = self.icons.rev.wrapping_add(1);
        }
        self.icons.reset_in_flight();
    }
}
