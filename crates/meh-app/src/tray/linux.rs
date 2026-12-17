use super::{OPEN, Picked, QUIT};
use gpui_kit::{App, Task};
use gtk::gdk_pixbuf::Pixbuf;
use ksni::{
    MenuItem, OfflineReason,
    blocking::{Handle, TrayMethods as _},
    menu::StandardItem,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::mpsc::UnboundedSender;

const PICTURE: &[u8] = include_bytes!("../../icons/48.png");

pub struct Icon {
    handle: Handle<Item>,
    is_there: Arc<AtomicBool>,
}

struct Item {
    picks: UnboundedSender<Picked>,
    picture: ksni::Icon,
    is_there: Arc<AtomicBool>,
}

impl Icon {
    pub fn show(picks: UnboundedSender<Picked>, cx: &App) -> Task<anyhow::Result<Self>> {
        cx.background_executor().spawn(async move {
            let is_there = Arc::new(AtomicBool::new(true));
            let item = Item {
                picks,
                picture: picture()?,
                is_there: is_there.clone(),
            };
            let handle = item.assume_sni_available(true).spawn()?;
            Ok(Self { handle, is_there })
        })
    }

    pub fn is_there(&self) -> bool {
        self.is_there.load(Ordering::Relaxed) && !self.handle.is_closed()
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        drop(self.handle.shutdown());
    }
}

fn picture() -> anyhow::Result<ksni::Icon> {
    let picture = Pixbuf::from_read(PICTURE)?.add_alpha(false, 0, 0, 0)?;
    let (width, height) = (picture.width(), picture.height());
    let row = width as usize * 4;
    let bytes = picture.read_pixel_bytes();
    let rows = bytes.chunks(picture.rowstride() as usize);
    let mut data: Vec<u8> = rows.flat_map(|bytes| &bytes[..row]).copied().collect();
    for rgba in data.as_chunks_mut::<4>().0 {
        rgba.rotate_right(1);
    }
    Ok(ksni::Icon {
        width,
        height,
        data,
    })
}

impl Item {
    fn pick(&self, picked: Picked) {
        let _ = self.picks.send(picked);
    }
}

fn item(name: &str, picked: Picked) -> MenuItem<Item> {
    let activate = move |item: &mut Item| item.pick(picked);
    StandardItem {
        label: name.into(),
        activate: Box::new(activate),
        ..Default::default()
    }
    .into()
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "meh".into()
    }

    fn title(&self) -> String {
        "meh".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.picture.clone()]
    }

    fn activate(&mut self, _: i32, _: i32) {
        self.pick(Picked::Open);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![item(OPEN, Picked::Open), item(QUIT, Picked::Quit)]
    }

    fn watcher_online(&self) {
        self.is_there.store(true, Ordering::Relaxed);
    }

    fn watcher_offline(&self, _: OfflineReason) -> bool {
        self.is_there.store(false, Ordering::Relaxed);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::picture;

    #[test]
    fn the_picture_is_argb_and_whole() {
        let picture = picture().unwrap();
        assert_eq!((picture.width, picture.height), (48, 48));
        assert_eq!(picture.data.len(), 48 * 48 * 4);
        assert_eq!(picture.data[0], 0, "its corners are see-through");
        let middle = (48 * 24 + 24) * 4;
        assert_eq!(picture.data[middle], 255);
    }
}
