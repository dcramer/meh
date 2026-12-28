use crate::{
    Gateway, Result,
    components::{connectors, projects, spaces},
    shared::{access::Caller, api::Routes},
};
use meh_link::{
    api::{endpoint::File, icons::GetIcon},
    shared::setting::CantSet,
};

const PNG: &str = "image/png";

pub fn routes() -> Routes {
    Routes::default().file(get_icon)
}

async fn get_icon(gateway: Gateway, _: Caller, asked: GetIcon) -> Result<File> {
    gateway.with(|core| {
        let view = core.view();
        let bytes = connectors::icon_png(&view, &asked.sum)
            .or_else(|| projects::icon_png(&view, &asked.sum))
            .or_else(|| spaces::icon_png(&view, &asked.sum))
            .ok_or(CantSet::Gone("icon"))?;
        Ok(File {
            mime: PNG.to_owned(),
            bytes,
        })
    })
}
