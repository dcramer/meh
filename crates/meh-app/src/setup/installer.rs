use crate::{
    shell::Shell,
    ui::{busy, sentence, trouble_line},
};
use gpui_kit::*;
use meh_desktop::{daemon_builds::DaemonBuilds, installer::Installer};

impl Shell {
    pub fn open_installer(&mut self, joins: bool, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let network = hub.runtime();
        let brings = match joins {
            true => hub.brings_to_join(),
            false => DaemonBuilds::for_a_gateway(hub.updates.carried.clone()),
        };
        let Some(setup) = &mut self.setup else { return };
        if matches!(setup.installer, Some(Ok(_))) {
            return;
        }
        setup.installer = None;
        let id = setup.id;
        cx.spawn(async move |shell, cx| {
            let opened = network.spawn(async move { Installer::open(brings).await });
            let opened = match opened.await {
                Ok(opened) => opened.map_err(|error| error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            let _ = shell.update(cx, |shell, cx| {
                let setup = shell.setup.as_mut().filter(|setup| setup.id == id);
                if let Some(setup) = setup {
                    setup.installer = Some(opened);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn has_an_installer(&self) -> bool {
        let installer = self.setup.as_ref().and_then(|it| it.installer.as_ref());
        matches!(installer, Some(Ok(_)))
    }

    pub fn install_command(
        &self,
        command: impl FnOnce(&Installer) -> String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let installer = self.setup.as_ref().and_then(|it| it.installer.as_ref());
        let command = match installer {
            None => return busy("Getting a command", cx),
            Some(Err(why)) => return trouble_line(&sentence(why), cx),
            Some(Ok(installer)) => command(installer),
        };
        let about = "It downloads meh from this app, so keep this open until it's done.";
        self.long_command_box(command, about, cx)
    }
}
