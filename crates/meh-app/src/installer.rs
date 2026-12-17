use crate::{
    setup::{busy, trouble_line},
    shell::{Shell, sentence},
    ui,
};
use gpui_kit::*;
use meh_client::{carried, installer::Installer};

impl Shell {
    pub fn open_installer(&mut self, cx: &mut Context<Self>) {
        let hub = self.hub.read(cx);
        let (network, found) = (hub.runtime(), hub.updates.carried.clone());
        let Some(setup) = &mut self.setup else { return };
        if matches!(setup.installer, Some(Ok(_))) {
            return;
        }
        setup.installer = None;
        let id = setup.id;
        let carried = cx.background_spawn(async move {
            match found.is_empty() {
                true => carried::all(),
                false => found,
            }
        });
        cx.spawn(async move |shell, cx| {
            let carried = carried.await;
            let opened = network.spawn(async move { Installer::open(carried).await });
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
        let about = "It gets meh from this app, so leave this open until it's done.";
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(self.command_box(command, cx))
            .child(ui::quiet(about, cx))
            .into_any_element()
    }
}
