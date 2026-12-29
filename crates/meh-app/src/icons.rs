use crate::{app_state::AppState, motion};
use gpui_kit::*;
use meh_client::{
    icon_loader::{self, IconFinish, IconLoader},
    link::Link,
};
use meh_link::{api::icons::LookForIcons, client::ClientError, icons::Icon};
use std::{collections::BTreeSet, io::Read as _, path::Path, sync::Arc, time::Instant};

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
pub struct Icons(IconLoader<Picture>);

impl Icons {
    pub fn reset_in_flight(&mut self) {
        self.0.reset_in_flight();
    }

    pub fn rev(&self) -> u64 {
        self.0.rev()
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn mark_in_flight_for_test(&mut self, sum: &str) {
        self.0.start_fetches([sum.to_owned()]);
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
        self.icons.0.get(&icon.sum).cloned()
    }

    pub fn icon_by_sum(&self, sum: &str) -> Option<Picture> {
        self.icons.0.get(sum).cloned()
    }

    pub fn icons_rev(&self) -> u64 {
        self.icons.rev()
    }

    pub fn look_for_icons(&mut self, cx: &mut Context<Self>) {
        self.board.says(LookForIcons {});
        self.bring_icons(cx);
    }

    pub fn bring_icons(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let wanted = icon_loader::all_icons(&self.index);
        let sums: BTreeSet<String> = wanted.keys().cloned().collect();
        let sync = self.icons.0.sync(&sums);
        for (_, picture) in sync.evicted {
            cx.drop_image(picture.image, None);
        }
        for sum in sync.fetch {
            if let Some(icon) = wanted.get(&sum).cloned() {
                self.bring_icon(&link, icon, sync.generation, cx);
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
                let picture = image.ok().map(|image| Picture {
                    image,
                    is: is.clone(),
                    came: Instant::now(),
                });
                let index = &hub.board.index;
                let result = hub.icons.0.finish(generation, &is.sum, picture, || {
                    icon_loader::is_wanted_icon(index, &is.sum, true)
                });
                match result {
                    IconFinish::Stored => cx.notify(),
                    IconFinish::Discarded(picture) => cx.drop_image(picture.image, None),
                    IconFinish::Failed => {}
                }
            });
        })
        .detach();
    }

    pub fn forget_icons(&mut self, cx: &mut Context<Self>) {
        for (_, picture) in self.icons.0.clear() {
            cx.drop_image(picture.image, None);
        }
    }
}
