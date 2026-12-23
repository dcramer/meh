use meh_client::fence::Fence;
use std::{path::PathBuf, sync::LazyLock};
use wry::{WebContext, WebViewBuilder};

const NO_WAYS_OUT: &str = "
    delete window.RTCPeerConnection;
    delete window.webkitRTCPeerConnection;
    delete window.WebTransport;
    if (window !== window.top) {
        delete Navigator.prototype.clipboard;
        delete Navigator.prototype.share;
        delete Document.prototype.execCommand;
    }
";

static FENCE: LazyLock<Fence> = LazyLock::new(Fence::raise);

pub fn open_to(domains: &[String]) {
    FENCE.open_to(domains);
}

pub fn inside(context: &mut Option<WebContext>) -> WebViewBuilder<'_> {
    let builder = builder(folder::of_pages(FENCE.port()), context);
    let builder = builder.with_initialization_script_for_main_only(NO_WAYS_OUT, false);
    closed(builder, FENCE.port())
}

pub fn outside(context: &mut Option<WebContext>) -> WebViewBuilder<'_> {
    builder(folder::of_preview(), context)
}

fn builder(folder: Option<PathBuf>, context: &mut Option<WebContext>) -> WebViewBuilder<'_> {
    *context = folder.map(|folder| WebContext::new(Some(folder)));
    match context {
        Some(context) => WebViewBuilder::new_with_web_context(context),
        None => WebViewBuilder::new(),
    }
}

#[cfg(windows)]
fn closed(builder: WebViewBuilder<'_>, port: u16) -> WebViewBuilder<'_> {
    use wry::WebViewBuilderExtWindows as _;
    builder
        .with_additional_browser_args(browser_args(port))
        .with_browser_accelerator_keys(false)
}

#[cfg(target_os = "linux")]
fn closed(builder: WebViewBuilder<'_>, port: u16) -> WebViewBuilder<'_> {
    builder.with_proxy_config(wry::ProxyConfig::Http(wry::ProxyEndpoint {
        host: std::net::Ipv4Addr::LOCALHOST.to_string(),
        port: port.to_string(),
    }))
}

#[cfg(target_os = "macos")]
fn closed(builder: WebViewBuilder<'_>, _: u16) -> WebViewBuilder<'_> {
    builder
}

#[cfg(any(windows, test))]
fn browser_args(port: u16) -> String {
    [
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
        "--autoplay-policy=no-user-gesture-required",
        "--webrtc-ip-handling-policy=disable_non_proxied_udp",
        "--host-resolver-rules=\"MAP * ~NOTFOUND , EXCLUDE 127.0.0.1\"",
        &format!("--proxy-server=http://127.0.0.1:{port}"),
    ]
    .join(" ")
}

#[cfg(windows)]
pub mod folder {
    use std::path::{Path, PathBuf};

    fn ours() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA").map(|data| Path::new(&data).join("meh"))
    }

    pub fn of_preview() -> Option<PathBuf> {
        Some(ours()?.join("web"))
    }

    pub fn of_pages(port: u16) -> Option<PathBuf> {
        Some(ours()?.join("pages").join(port.to_string()))
    }

    pub fn tidy() {
        let Some(pages) = ours().map(|ours| ours.join("pages")) else {
            return;
        };
        for old in std::fs::read_dir(pages).into_iter().flatten().flatten() {
            let old = old.path();
            let unused = old.with_extension("old");
            if std::fs::rename(&old, &unused).is_ok() {
                let _ = std::fs::remove_dir_all(unused);
            }
        }
    }
}

#[cfg(not(windows))]
mod folder {
    use std::path::PathBuf;

    pub fn of_preview() -> Option<PathBuf> {
        None
    }

    pub fn of_pages(_: u16) -> Option<PathBuf> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn the_browser_has_no_way_around_it() {
        let args = browser_args(7000);
        assert!(args.contains("--proxy-server=http://127.0.0.1:7000"));
        assert!(args.contains("disable_non_proxied_udp"));
        assert!(args.contains("MAP * ~NOTFOUND"));
    }
}
