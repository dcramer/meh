use gtk::glib::object::ObjectExt as _;
use raw_window_handle::HasWindowHandle;
use wry::{WebView, WebViewBuilder, WebViewExtUnix as _};

pub fn build(
    parent: &impl HasWindowHandle,
    builder: WebViewBuilder<'_>,
    crashed: impl Fn() + 'static,
) -> wry::Result<WebView> {
    let view = builder.build_as_child(parent)?;
    view.webview()
        .connect_local("web-process-terminated", false, move |_| {
            crashed();
            None
        });
    Ok(view)
}
