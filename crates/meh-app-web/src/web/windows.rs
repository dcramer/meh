use super::*;
use windows::Win32::{
    Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, HRGN, RGN_DIFF, SetWindowRgn},
    UI::WindowsAndMessaging::PostQuitMessage,
};
use wry::WebViewExtWindows as _;

pub struct Cutter;

pub fn take_down(drop: impl FnOnce()) {
    drop();
}

pub fn build(
    parent: &Parent,
    builder: WebViewBuilder<'_>,
    crashed: impl Fn() + 'static,
) -> anyhow::Result<(WebView, Cutter)> {
    let built = crashes::build(parent, builder, crashed);
    if let Err(wry::Error::WebView2Error(webview2_com::Error::TaskCanceled)) = &built {
        unsafe { PostQuitMessage(0) };
    }
    Ok((built?, Cutter))
}

pub fn zoom(_: f32, zoom: f32) -> f64 {
    zoom.into()
}

impl Cutter {
    pub fn focus(&self, view: &WebView) {
        let _ = view.focus();
    }

    pub fn let_go(&self, view: &WebView) {
        let _ = view.focus_parent();
    }

    pub fn show(&self, view: &WebView, visible: bool, holes: &[(i32, i32, u32, u32)]) {
        unsafe {
            let region = (!holes.is_empty()).then(|| {
                let all = CreateRectRgn(0, 0, 32767, 32767);
                for &(x, y, width, height) in holes {
                    let (right, bottom) = (x + width as i32, y + height as i32);
                    let hole = CreateRectRgn(x, y, right, bottom);
                    CombineRgn(Some(all), Some(all), Some(hole), RGN_DIFF);
                    let _ = DeleteObject(hole.into());
                }
                all
            });
            if SetWindowRgn(view.hwnd(), region, true) == 0 {
                tracing::error!("couldn't make room over the conversation");
                let _ = region.map(|region: HRGN| DeleteObject(region.into()));
            }
        }
        let _ = view.set_visible(visible);
    }
}

pub fn start(_: &App) -> anyhow::Result<()> {
    Ok(())
}

pub fn copied_in_a_page() -> Option<Option<ClipboardItem>> {
    None
}
