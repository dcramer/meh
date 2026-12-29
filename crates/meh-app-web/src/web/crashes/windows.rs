use raw_window_handle::HasWindowHandle;
use webview2_com::{
    Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    },
    ProcessFailedEventHandler,
};
use wry::{WebView, WebViewBuilder, WebViewExtWindows as _};

pub fn build(
    parent: &impl HasWindowHandle,
    builder: WebViewBuilder<'_>,
    crashed: impl Fn() + 'static,
) -> wry::Result<WebView> {
    let view = builder.build_as_child(parent)?;
    let handler = ProcessFailedEventHandler::create(Box::new(move |_, failed| {
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
        if let Some(failed) = failed {
            unsafe { failed.ProcessFailedKind(&mut kind)? };
        }
        if kind == COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED {
            crashed();
        }
        Ok(())
    }));
    let registered = unsafe {
        let web = view.controller().CoreWebView2();
        web.and_then(|web| web.add_ProcessFailed(&handler, &mut 0))
    };
    if let Err(error) = registered {
        meh_telemetry::report!(error, "won't hear if the conversation page crashes");
    }
    Ok(view)
}
