use objc2::{AllocAnyThread as _, MainThreadMarker, rc::Retained};
use objc2_app_kit::{NSApplication, NSImage};
use objc2_foundation::NSData;

const ICON: &[u8] = include_bytes!("../icons/meh.icns");

pub fn show_own_icon() {
    let Some((main_thread, icon)) = MainThreadMarker::new().zip(icon()) else {
        tracing::warn!("couldn't show meh's icon in the Dock");
        return;
    };
    let app = NSApplication::sharedApplication(main_thread);
    unsafe { app.setApplicationIconImage(Some(&icon)) };
}

fn icon() -> Option<Retained<NSImage>> {
    NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(ICON))
}

#[cfg(test)]
mod tests {
    #[test]
    fn macos_can_read_the_icon() {
        assert!(super::icon().is_some_and(|icon| icon.isValid()));
    }
}
