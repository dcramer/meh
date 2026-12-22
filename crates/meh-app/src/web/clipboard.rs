use gpui_kit::{ClipboardItem, Image, ImageFormat};
use gtk::gdk::{Atom, SELECTION_CLIPBOARD, selection_owner_get};

pub fn is_from_a_page() -> bool {
    gtk::is_initialized_main_thread() && selection_owner_get(&SELECTION_CLIPBOARD).is_some()
}

pub fn read() -> Option<ClipboardItem> {
    let copied = gtk::Clipboard::get(&SELECTION_CLIPBOARD);
    let picture = copied.wait_for_contents(&Atom::intern(ImageFormat::Png.mime_type()));
    let picture = picture.map(|it| it.data()).filter(|it| !it.is_empty());
    match picture {
        Some(bytes) => Some(ClipboardItem::new_image(&Image::from_bytes(
            ImageFormat::Png,
            bytes,
        ))),
        None => Some(ClipboardItem::new_string(copied.wait_for_text()?.into())),
    }
}
