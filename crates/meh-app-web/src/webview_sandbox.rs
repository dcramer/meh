#[cfg(target_os = "linux")]
#[path = "webview_sandbox/linux.rs"]
mod linux;
#[cfg(target_os = "macos")]
#[path = "webview_sandbox/mac.rs"]
mod mac;

#[cfg(target_os = "linux")]
pub use linux::close_ways_out;

use meh_client::domain_proxy::{DomainProxy, Gates};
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

static FENCE: LazyLock<DomainProxy> = LazyLock::new(DomainProxy::raise);
static WITHOUT_GATES: LazyLock<DomainProxy> = LazyLock::new(DomainProxy::raise);

pub fn gates() -> Gates {
    FENCE.gates()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Reaches {
    WhatACardNames,
    Nothing,
}

impl Reaches {
    fn port(self) -> u16 {
        match self {
            Self::WhatACardNames => FENCE.port(),
            Self::Nothing => WITHOUT_GATES.port(),
        }
    }
}

pub struct Inside<'a> {
    pub builder: WebViewBuilder<'a>,
    pub is_closed: bool,
    #[cfg(target_os = "linux")]
    pub rules: Option<linux::Rules>,
}

pub async fn inside(reaches: Reaches, context: &mut Option<WebContext>) -> Inside<'_> {
    let port = reaches.port();
    let builder = builder(folder::of_pages(port), context);
    let builder = builder.with_initialization_script_for_main_only(NO_WAYS_OUT, false);
    closed(builder, port).await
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
async fn closed(builder: WebViewBuilder<'_>, port: u16) -> Inside<'_> {
    use wry::WebViewBuilderExtWindows as _;
    Inside {
        builder: builder
            .with_additional_browser_args(browser_args(port))
            .with_browser_accelerator_keys(false),
        is_closed: true,
    }
}

#[cfg(target_os = "linux")]
async fn closed(builder: WebViewBuilder<'_>, port: u16) -> Inside<'_> {
    let proxy = wry::ProxyConfig::Http(wry::ProxyEndpoint {
        host: std::net::Ipv4Addr::LOCALHOST.to_string(),
        port: port.to_string(),
    });
    let rules = linux::compile_rules().await;
    let rules = rules
        .inspect_err(|error| {
            meh_telemetry::report!(error, "pages in a conversation can't be shown");
        })
        .ok();
    Inside {
        builder: builder.with_proxy_config(proxy),
        is_closed: rules.is_some(),
        rules,
    }
}

#[cfg(target_os = "macos")]
async fn closed(builder: WebViewBuilder<'_>, port: u16) -> Inside<'_> {
    use wry::WebViewBuilderExtMacos as _;
    match mac::closed(port).await {
        Ok(made) => Inside {
            builder: builder.with_webview_configuration(made),
            is_closed: true,
        },
        Err(error) => {
            meh_telemetry::report!(error, "pages in a conversation can't be shown");
            Inside {
                builder,
                is_closed: false,
            }
        }
    }
}

#[cfg(any(windows, test))]
fn browser_args(port: u16) -> String {
    [
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
        "--autoplay-policy=no-user-gesture-required",
        "--webrtc-ip-handling-policy=disable_non_proxied_udp",
        "--host-resolver-rules=\"MAP * ~NOTFOUND , EXCLUDE 127.0.0.1\"",
        &format!("--proxy-server=http://127.0.0.1:{port}"),
        "--proxy-bypass-list=<-loopback>",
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
        assert!(args.contains("--proxy-bypass-list=<-loopback>"));
        assert!(args.contains("disable_non_proxied_udp"));
        assert!(args.contains("MAP * ~NOTFOUND"));
    }
}
