use gpui_kit::*;
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use std::{
    cell::{Cell, OnceCell, RefCell},
    mem::ManuallyDrop,
    rc::Weak,
};
use wry::{
    PageLoadEvent, Rect, WebView, WebViewBuilder,
    dpi::{PhysicalPosition, PhysicalSize},
};

#[cfg(target_os = "macos")]
#[path = "web/accessibility.rs"]
mod accessibility;
#[cfg(any(not(windows), test))]
#[path = "web/clip_rects.rs"]
mod clip_rects;
#[path = "web/crashes.rs"]
pub mod crashes;
#[cfg(target_os = "macos")]
#[path = "web/hit_test_view.rs"]
pub mod hit_test_view;
#[cfg(any(not(target_os = "macos"), test))]
#[path = "web/image_formats.rs"]
mod image_formats;
#[cfg_attr(target_os = "linux", path = "web/linux.rs")]
#[cfg_attr(target_os = "macos", path = "web/mac.rs")]
#[cfg_attr(windows, path = "web/windows.rs")]
mod native;

#[cfg(not(target_os = "macos"))]
pub use native::copy_image;
#[cfg(target_os = "linux")]
pub use native::{
    Cutter, build, on_unused_key, pastes_with_middle_click, selected_in_a_page, zoom,
};
pub use native::{copied_in_a_page, start};

#[derive(Clone, Debug, Default, PartialEq)]
struct Shape {
    visible: bool,
    origin: (i32, i32),
    size: (u32, u32),
    holes: Vec<(i32, i32, u32, u32)>,
}

pub struct Parent(pub RawWindowHandle);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Ok(unsafe { WindowHandle::borrow_raw(self.0) })
    }
}

struct Made {
    view: ManuallyDrop<WebView>,
    cutter: native::Cutter,
}

impl Made {
    fn go(&self, url: &str) {
        if let Err(error) = self.view.load_url(url) {
            meh_telemetry::report!(error, "the conversation page couldn't open something");
        }
    }
}

impl Drop for Made {
    fn drop(&mut self) {
        native::take_down(|| unsafe { ManuallyDrop::drop(&mut self.view) });
    }
}

#[derive(Default)]
pub struct Web {
    made: OnceCell<Made>,
    goes_to: RefCell<Option<String>>,
    shape: RefCell<Shape>,
    scale: Cell<f32>,
    background: Cell<Option<(u8, u8, u8, u8)>>,
    shaded: Cell<Option<[f32; 4]>>,
}

impl Web {
    pub fn make(
        web: &Weak<Self>,
        cx: &mut AsyncWindowContext,
        builder: WebViewBuilder<'_>,
        loaded: impl Fn() + 'static,
        crashed: impl Fn() + 'static,
    ) -> anyhow::Result<()> {
        if web.strong_count() == 0 {
            return Ok(());
        }
        let parent = cx.update(|window, _| {
            HasWindowHandle::window_handle(window).map(|handle| Parent(handle.as_raw()))
        })??;
        let nowhere = Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(1, 1).into(),
        };
        let page = web.clone();
        let mut builder = builder
            .with_bounds(nowhere)
            .with_focused(false)
            .with_on_page_load_handler(move |event, _| {
                if matches!(event, PageLoadEvent::Finished) {
                    if let Some(web) = page.upgrade() {
                        web.shade_again();
                    }
                    loaded();
                }
            });
        if let Some(rgba) = web.upgrade().and_then(|web| web.background.get()) {
            builder = builder.with_background_color(rgba);
        }
        let (view, cutter) = native::build(&parent, builder, crashed)?;
        cutter.show(&view, false, &[]);
        let made = Made {
            view: ManuallyDrop::new(view),
            cutter,
        };
        if let Some(web) = web.upgrade() {
            if let Some(url) = web.goes_to.take() {
                made.go(&url);
            }
            let _ = web.made.set(made);
        }
        Ok(())
    }

    pub fn run(&self, script: &str) {
        let Some(made) = self.made.get() else { return };
        if let Err(error) = made.view.evaluate_script(script) {
            meh_telemetry::report!(error, "the conversation page didn't take a message");
        }
    }

    pub fn go(&self, url: &str) {
        match self.made.get() {
            Some(made) => made.go(url),
            None => drop(self.goes_to.replace(Some(url.to_owned()))),
        }
    }

    pub fn set_background(&self, rgba: (u8, u8, u8, u8)) {
        if self.background.replace(Some(rgba)) == Some(rgba) {
            return;
        }
        if let Some(made) = self.made.get() {
            let _ = made.view.set_background_color(rgba);
        }
    }

    pub fn shade(&self, rgba: Option<[f32; 4]>) {
        if self.shaded.replace(rgba) != rgba {
            self.run(&shade_script(rgba));
        }
    }

    fn shade_again(&self) {
        if let Some(rgba) = self.shaded.get() {
            self.run(&shade_script(Some(rgba)));
        }
    }

    pub fn url(&self) -> Option<String> {
        self.made.get()?.view.url().ok()
    }

    pub fn reload(&self) {
        if let Some(made) = self.made.get() {
            let _ = made.view.reload();
        }
    }

    pub fn snapshot_png(&self) -> futures_channel::oneshot::Receiver<Result<Vec<u8>, String>> {
        let (tx, rx) = futures_channel::oneshot::channel();
        let Some(made) = self.made.get() else {
            let _ = tx.send(Err("webview is not ready".to_owned()));
            return rx;
        };
        native::snapshot_png(&made.view, tx);
        rx
    }

    #[cfg(target_os = "linux")]
    pub fn view(&self) -> Option<&WebView> {
        self.made.get().map(|made| &*made.view)
    }

    #[cfg(target_os = "linux")]
    pub fn on_unused_key(&self, takes: impl Fn(&Keystroke) -> bool + 'static) {
        if let Some(made) = self.made.get() {
            native::on_unused_key(&made.view, takes);
        }
    }

    pub fn focus(&self) {
        if let Some(made) = self.made.get() {
            made.cutter.focus(&made.view);
        }
    }

    pub fn let_go(&self) {
        if let Some(made) = self.made.get() {
            made.cutter.let_go(&made.view);
        }
    }

    pub fn place(
        &self,
        bounds: Option<Bounds<Pixels>>,
        over: &[Bounds<Pixels>],
        scale: f32,
        zoom: f32,
    ) {
        let Some(Made { view, cutter }) = self.made.get() else {
            return;
        };
        let physical = |value: Pixels| (f32::from(value) * scale).round() as i32;
        let shape = match bounds {
            Some(bounds) if bounds.size.width > px(1.) && bounds.size.height > px(1.) => {
                let holes = over
                    .iter()
                    .filter(|hole| hole.intersects(&bounds))
                    .map(|hole| {
                        let at = hole.origin - bounds.origin;
                        (
                            physical(at.x),
                            physical(at.y),
                            physical(hole.size.width) as u32,
                            physical(hole.size.height) as u32,
                        )
                    });
                Shape {
                    visible: true,
                    origin: (physical(bounds.origin.x), physical(bounds.origin.y)),
                    size: (
                        physical(bounds.size.width) as u32,
                        physical(bounds.size.height) as u32,
                    ),
                    holes: holes.collect(),
                }
            }
            _ => Shape {
                visible: false,
                ..self.shape.borrow().clone()
            },
        };
        if self.scale.get() != scale {
            self.scale.set(scale);
            let _ = view.zoom(native::zoom(scale, zoom));
        }
        let was = self.shape.replace(shape.clone());
        if was == shape {
            return;
        }
        if shape.visible && (was.origin, was.size) != (shape.origin, shape.size) {
            let position = PhysicalPosition::new(shape.origin.0, shape.origin.1).into();
            let size = PhysicalSize::new(shape.size.0, shape.size.1).into();
            let _ = view.set_bounds(Rect { position, size });
        }
        let resized = shape.visible && was.size != shape.size;
        if resized || (was.visible, &was.holes) != (shape.visible, &shape.holes) {
            cutter.show(view, shape.visible, &shape.holes);
        }
    }
}

fn shade_script(rgba: Option<[f32; 4]>) -> String {
    let colour = rgba.map_or("transparent".to_owned(), |[r, g, b, a]| {
        let [r, g, b] = [r, g, b].map(|part| (part * 255.).round());
        format!("rgba({r}, {g}, {b}, {a})")
    });
    format!(
        "(() => {{
            let shade = document.getElementById('meh-shade');
            if (!shade) {{
                shade = document.createElement('div');
                shade.id = 'meh-shade';
                shade.setAttribute('aria-hidden', 'true');
                shade.style.cssText =
                    'position:fixed;inset:0;z-index:2147483647;pointer-events:none';
                document.documentElement.append(shade);
            }}
            shade.style.background = '{colour}';
        }})();"
    )
}

const MAX_SNAPSHOT_BYTES: usize = 512 * 1024;
const MAX_SNAPSHOT_DIM: u32 = 1280;

pub fn cap_png_bytes(png: Vec<u8>) -> Result<Vec<u8>, String> {
    use image::{ImageFormat, imageops::FilterType};
    use std::io::Cursor;

    let decoded = image::load_from_memory_with_format(&png, ImageFormat::Png)
        .map_err(|e| format!("invalid PNG snapshot: {e}"))?;
    let max_dim = decoded.width().max(decoded.height());
    if png.len() <= MAX_SNAPSHOT_BYTES && max_dim <= MAX_SNAPSHOT_DIM {
        return Ok(png);
    }
    let mut scale = (f64::from(MAX_SNAPSHOT_DIM) / f64::from(max_dim.max(1))).min(1.0);
    for _ in 0..6 {
        let target_w = ((f64::from(decoded.width()) * scale).round() as u32).max(1);
        let target_h = ((f64::from(decoded.height()) * scale).round() as u32).max(1);
        let resized = if target_w < decoded.width() || target_h < decoded.height() {
            decoded.resize_exact(target_w, target_h, FilterType::Triangle)
        } else {
            decoded.clone()
        };
        let mut out = Vec::new();
        resized
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .map_err(|e| format!("failed to re-encode PNG snapshot: {e}"))?;
        if out.len() <= MAX_SNAPSHOT_BYTES
            && resized.width() <= MAX_SNAPSHOT_DIM
            && resized.height() <= MAX_SNAPSHOT_DIM
        {
            return Ok(out);
        }
        scale *= 0.75;
    }
    Err(format!(
        "PNG snapshot exceeds maximum size of {MAX_SNAPSHOT_BYTES} bytes"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, ImageFormat, Rgba};
    use std::io::Cursor;
    use std::prelude::v1::test;

    fn solid_png(width: u32, height: u32) -> Vec<u8> {
        let img = ImageBuffer::from_pixel(width, height, Rgba([20u8, 40, 80, 255]));
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .unwrap();
        out
    }

    #[test]
    fn cap_png_bytes_bounds_both_wide_and_tall_images_preserving_aspect() {
        let small = solid_png(320, 240);
        assert_eq!(cap_png_bytes(small.clone()).unwrap(), small);

        let tall = cap_png_bytes(solid_png(400, 2560)).unwrap();
        let tall_dec = image::load_from_memory_with_format(&tall, ImageFormat::Png).unwrap();
        assert_eq!(tall_dec.height(), 1280);
        assert_eq!(tall_dec.width(), 200);

        let wide = cap_png_bytes(solid_png(2560, 640)).unwrap();
        let wide_dec = image::load_from_memory_with_format(&wide, ImageFormat::Png).unwrap();
        assert_eq!(wide_dec.width(), 1280);
        assert_eq!(wide_dec.height(), 320);
    }
}
