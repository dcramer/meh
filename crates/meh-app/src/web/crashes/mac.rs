use raw_window_handle::HasWindowHandle;
use wry::{WebView, WebViewBuilder, WebViewBuilderExtDarwin as _};

pub fn build(
    parent: &impl HasWindowHandle,
    builder: WebViewBuilder<'_>,
    crashed: impl Fn() + 'static,
) -> wry::Result<WebView> {
    let builder = builder.with_on_web_content_process_terminate_handler(crashed);
    builder.build_as_child(parent)
}
