use crate::shell::Shell;
use gpui_kit::*;
use meh_client::{local_host::LocalHost, tabs::local_port, webview_inbound::opens_outside};
use meh_desktop::localhost_proxy::{Connect, RemotePort};
use meh_link::{api::tunnel::ConnectToPort, client::ClientError};
use meh_proto::id::ThreadId;
use std::sync::Arc;

impl Shell {
    pub(crate) fn open_in_browser(
        &mut self,
        thread: ThreadId,
        url: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hub = self.hub.read(cx);
        let host = LocalHost::of_thread(&hub.index, thread);
        let read = host.as_ref().and_then(|host| host.read_url(url));
        let url = read.unwrap_or_else(|| url.to_owned());
        let (Some(port), Some(host)) = (local_port(&url), host) else {
            if opens_outside(&url) {
                cx.open_url(&url);
            }
            return;
        };
        let Some(device) = hub.index.threads.get(&thread).map(|listed| listed.worker) else {
            return;
        };
        if hub.is_here(device) {
            return cx.open_url(&host.url(&url));
        }
        let Some(live) = hub.live() else {
            return self.failed("Couldn't open this page", "The gateway is offline.", cx);
        };
        let proxies = hub.localhost_proxies.clone();
        let tunnels = live.clone();
        let connect: Connect = Arc::new(move || {
            let tunnel = tunnels.connect(ConnectToPort { thread, port });
            let tunnel = tunnel.while_its_wanted();
            Box::pin(async move { tunnel.await.map_err(|error| error.to_string()) })
        });
        let remote = RemotePort {
            device,
            port,
            host,
            connect,
        };
        let opened = live.runs(async move {
            let opened = proxies.open(remote, &url).await;
            opened.map_err(|error| ClientError::GaveUp(error.to_string()))
        });
        self.ask_either(opened, window, cx, |shell, opened, _, cx| match opened {
            Ok(url) => cx.open_url(&url),
            Err(why) => shell.failed("Couldn't open this page", &why, cx),
        });
    }
}
