use super::{OPEN, Picked, QUIT};
use gpui_kit::{App, Task};
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;
use tray_icon::{
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

const IN_THE_PROGRAM: u16 = 1;

pub struct Icon {
    _icon: TrayIcon,
}

impl Icon {
    pub fn show(picks: UnboundedSender<Picked>, _: &App) -> Task<anyhow::Result<Self>> {
        Task::ready(Self::new(picks))
    }

    fn new(picks: UnboundedSender<Picked>) -> anyhow::Result<Self> {
        let [open, quit] = [OPEN, QUIT].map(|name| MenuItem::with_id(name, name, true, None));
        let menu = Menu::with_items(&[&open, &quit])?;
        let picture = tray_icon::Icon::from_resource(IN_THE_PROGRAM, None)?;
        let icon = TrayIconBuilder::new()
            .with_tooltip("meh")
            .with_icon(picture)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()?;
        let clicks = picks.clone();
        TrayIconEvent::set_event_handler(Some(move |event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let _ = clicks.send(Picked::Open);
            }
        }));
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let picked = match event.id.0.as_str() {
                OPEN => Picked::Open,
                QUIT => Picked::Quit,
                _ => return,
            };
            let _ = picks.send(picked);
        })));
        Ok(Self { _icon: icon })
    }

    pub fn is_there(&self) -> bool {
        true
    }
}
