use super::*;
use windows::{
    Win32::{
        Foundation::HANDLE,
        Graphics::Gdi::{CombineRgn, CreateRectRgn, DeleteObject, HRGN, RGN_DIFF, SetWindowRgn},
        System::{
            DataExchange::{
                CloseClipboard, EmptyClipboard, OpenClipboard, RegisterClipboardFormatW,
                SetClipboardData,
            },
            Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
            Ole::CF_DIB,
        },
        UI::WindowsAndMessaging::PostQuitMessage,
    },
    core::{Owned, PCWSTR, w},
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

pub fn copy_image(image: &Image) -> anyhow::Result<()> {
    let own = match image.format {
        ImageFormat::Png => Some(w!("PNG")),
        ImageFormat::Jpeg => Some(w!("JFIF")),
        ImageFormat::Gif => Some(w!("GIF")),
        ImageFormat::Svg => Some(w!("image/svg+xml")),
        _ => None,
    };
    let mut formats = vec![];
    if let Some(own) = own {
        formats.push((registered(own)?, image.bytes.clone()));
    }
    if image.format != ImageFormat::Svg {
        match converted(image) {
            Ok(converted) => formats.extend(converted),
            Err(error) if formats.is_empty() => return Err(error),
            Err(error) => tracing::warn!("couldn't convert a copied image: {error}"),
        }
    }
    let _open = OpenedClipboard::new()?;
    unsafe { EmptyClipboard()? };
    for (format, bytes) in formats {
        set_clipboard_bytes(format, &bytes)?;
    }
    Ok(())
}

fn converted(image: &Image) -> anyhow::Result<Vec<(u32, Vec<u8>)>> {
    let pixels = image_formats::decode(image)?;
    let mut formats = vec![];
    if image.format != ImageFormat::Png {
        formats.push((registered(w!("PNG"))?, image_formats::png(&pixels)?));
    }
    formats.push((CF_DIB.0.into(), image_formats::dib(pixels)));
    Ok(formats)
}

fn registered(name: PCWSTR) -> anyhow::Result<u32> {
    let format = unsafe { RegisterClipboardFormatW(name) };
    anyhow::ensure!(format != 0, windows::core::Error::from_thread());
    Ok(format)
}

struct OpenedClipboard;

impl OpenedClipboard {
    fn new() -> anyhow::Result<Self> {
        unsafe { OpenClipboard(None)? };
        Ok(Self)
    }
}

impl Drop for OpenedClipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}

fn set_clipboard_bytes(format: u32, bytes: &[u8]) -> anyhow::Result<()> {
    unsafe {
        let memory = Owned::new(GlobalAlloc(GMEM_MOVEABLE, bytes.len())?);
        let to = GlobalLock(*memory).cast::<u8>();
        anyhow::ensure!(!to.is_null(), windows::core::Error::from_thread());
        to.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        let _ = GlobalUnlock(*memory);
        SetClipboardData(format, Some(HANDLE(memory.0)))?;
        std::mem::forget(memory);
    }
    Ok(())
}

pub fn snapshot_png(
    view: &WebView,
    done: futures_channel::oneshot::Sender<Result<Vec<u8>, String>>,
) {
    use std::cell::RefCell;
    use webview2_com::{
        CapturePreviewCompletedHandler,
        Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
    };
    use windows::Win32::{
        Foundation::HGLOBAL, System::Com::StructuredStorage::CreateStreamOnHGlobal,
    };

    let stream = match unsafe { CreateStreamOnHGlobal(HGLOBAL::default(), true) } {
        Ok(s) => s,
        Err(e) => {
            let _ = done.send(Err(format!("failed to create snapshot stream: {e}")));
            return;
        }
    };
    let stream_copy = stream.clone();
    let tx = RefCell::new(Some(done));
    let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
        if let Some(tx) = tx.borrow_mut().take() {
            let out = match result {
                Ok(()) => read_stream_hglobal(&stream_copy),
                Err(e) => Err(format!("WebView2 CapturePreview failed: {e}")),
            };
            let _ = tx.send(out);
        }
        Ok(())
    }));
    let call = unsafe {
        view.webview().CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
            &stream,
            &handler,
        )
    };
    if let Err(e) = call {
        tracing::warn!("WebView2 CapturePreview call failed: {e}");
    }
}

fn read_stream_hglobal(stream: &windows::Win32::System::Com::IStream) -> Result<Vec<u8>, String> {
    use windows::Win32::System::{
        Com::StructuredStorage::GetHGlobalFromStream,
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    };

    unsafe {
        let hglobal = GetHGlobalFromStream(stream)
            .map_err(|e| format!("GetHGlobalFromStream failed: {e}"))?;
        let size = GlobalSize(hglobal);
        if size == 0 {
            return Err("snapshot stream was empty".to_owned());
        }
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            return Err("GlobalLock returned null".to_owned());
        }
        let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), size).to_vec();
        let _ = GlobalUnlock(hglobal);
        Ok(bytes)
    }
}
