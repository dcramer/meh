use gpui_kit::*;
use image::RgbaImage;
use std::{
    path::Path,
    rc::Rc,
    sync::{Arc, LazyLock},
};

pub const NO_DISPLAY: &str = "meh needs X11, or XWayland on a Wayland desktop. DISPLAY isn't set.";

static ICON: LazyLock<Option<Arc<RgbaImage>>> = LazyLock::new(|| {
    let picture = image::load_from_memory(include_bytes!("../icons/128.png")).ok()?;
    Some(Arc::new(picture.into_rgba8()))
});

pub fn platform() -> Rc<dyn Platform> {
    gpui_platform_linux::linux_platform(WindowingModes::X11)
}

pub fn is_there() -> bool {
    let display = GraphicalEnvironment::detect().x11_display;
    display.is_some_and(|display| !display.is_empty())
}

pub fn icon() -> Option<Arc<RgbaImage>> {
    ICON.clone()
}

pub fn let_pages_draw() {
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    let has_nvidia = Path::new("/proc/driver/nvidia/version").exists();
    for name in what_pages_need(&kernel, has_nvidia) {
        if std::env::var_os(name).is_none() {
            unsafe { std::env::set_var(name, "1") };
        }
    }
}

fn what_pages_need(kernel: &str, has_nvidia: bool) -> Vec<&'static str> {
    let is_wsl = kernel.to_lowercase().contains("microsoft");
    let needs = [
        (is_wsl, "WEBKIT_DISABLE_COMPOSITING_MODE"),
        (is_wsl || has_nvidia, "WEBKIT_DISABLE_DMABUF_RENDERER"),
    ];
    let needs = needs.into_iter().filter(|(needed, _)| *needed);
    needs.map(|(_, name)| name).collect()
}

#[cfg(test)]
pub mod mock_shell;
#[cfg(test)]
pub mod screen;
#[cfg(test)]
mod web_tests;
#[cfg(test)]
mod tests {
    use super::{icon, what_pages_need};

    #[test]
    fn a_window_has_an_icon() {
        assert_eq!(icon().unwrap().dimensions(), (128, 128));
    }

    #[test]
    fn pages_draw_without_shared_buffers_on_nvidia_and_in_wsl() {
        let shared = "WEBKIT_DISABLE_DMABUF_RENDERER";
        let composited = "WEBKIT_DISABLE_COMPOSITING_MODE";
        assert!(what_pages_need("7.3.8-1-cachyos", false).is_empty());
        assert_eq!(what_pages_need("7.3.8-1-cachyos", true), [shared]);
        let wsl = "6.6.87.2-microsoft-standard-WSL2";
        assert_eq!(what_pages_need(wsl, false), [composited, shared]);
    }
}
