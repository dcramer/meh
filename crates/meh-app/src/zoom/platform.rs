use super::{Zoom, passed_on, window::Zoomed};
use futures_channel::oneshot;
use gpui_kit::*;
use meh_app_web::web;
use smallvec::SmallVec;
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

#[cfg(all(test, windows))]
mod windows_clipboard;

pub struct Zooming {
    pub real: Rc<dyn Platform>,
    pub zoom: Zoom,
}

#[deny(clippy::missing_trait_methods)]
impl Platform for Zooming {
    fn open_window(
        &self,
        handle: AnyWindowHandle,
        options: WindowParams,
    ) -> Result<Box<dyn PlatformWindow>> {
        let real = self.real.open_window(handle, options)?;
        let zoom = self.zoom.clone();
        Ok(Box::new(Zoomed { real, zoom }))
    }

    fn read_from_clipboard(&self) -> Option<ClipboardItem> {
        web::copied_in_a_page().unwrap_or_else(|| self.real.read_from_clipboard())
    }

    fn read_from_clipboard_async(&self) -> Task<Result<Option<ClipboardItem>, ClipboardReadError>> {
        match web::copied_in_a_page() {
            Some(copied) => Task::ready(Ok(copied)),
            None => self.real.read_from_clipboard_async(),
        }
    }

    fn write_to_clipboard(&self, item: ClipboardItem) {
        #[cfg(not(target_os = "macos"))]
        if let [ClipboardEntry::Image(image)] = item.entries() {
            if let Err(error) = web::copy_image(image) {
                meh_telemetry::report!(error, "couldn't copy an image");
            }
            return;
        }
        self.real.write_to_clipboard(item);
    }

    #[cfg(target_os = "linux")]
    fn read_from_primary(&self) -> Option<ClipboardItem> {
        if !web::pastes_with_middle_click() {
            return None;
        }
        web::selected_in_a_page().unwrap_or_else(|| self.real.read_from_primary())
    }

    passed_on! {
        fn platform_info(&self) -> PlatformInfo;
        fn background_executor(&self) -> BackgroundExecutor;
        fn foreground_executor(&self) -> ForegroundExecutor;
        fn text_system(&self) -> Arc<dyn PlatformTextSystem>;
        fn run(&self, on_finish_launching: Box<dyn FnOnce()>);
        fn quit(&self);
        fn set_initial_windowing(&self, request: WindowingRequest);
        fn request_windowing(&self, request: WindowingRequest) -> Task<Result<()>>;
        fn restart(&self, binary_path: Option<PathBuf>, arguments: Vec<OsString>);
        fn activate(&self, ignoring_other_apps: bool);
        fn set_activation_policy(&self, policy: ActivationPolicy);
        fn hide(&self);
        fn hide_other_apps(&self);
        fn unhide_other_apps(&self);
        fn displays(&self) -> Vec<Rc<dyn PlatformDisplay>>;
        fn primary_display(&self) -> Option<Rc<dyn PlatformDisplay>>;
        fn on_displays_changed(&self, callback: Box<dyn FnMut()>);
        fn active_window(&self) -> Option<AnyWindowHandle>;
        fn window_stack(&self) -> Option<Vec<AnyWindowHandle>>;
        fn is_screen_capture_supported(&self) -> bool;
        fn screen_capture_sources(&self) -> oneshot::Receiver<Result<Vec<Rc<dyn ScreenCaptureSource>>>>;
        fn window_appearance(&self) -> WindowAppearance;
        fn set_window_appearance(&self, appearance: Option<WindowAppearance>);
        fn button_layout(&self) -> Option<WindowButtonLayout>;
        fn text_scale_factor(&self) -> f32;
        fn on_text_scale_factor_change(&self, callback: Box<dyn FnMut()>);
        fn open_url(&self, url: &str);
        fn on_open_urls(&self, callback: Box<dyn FnMut(Vec<String>)>);
        fn register_url_scheme(&self, url: &str) -> Task<Result<()>>;
        fn prompt_for_paths(&self, options: PathPromptOptions) -> oneshot::Receiver<Result<Option<Vec<PathBuf>>>>;
        fn prompt_for_new_path(&self, directory: &Path, suggested_name: Option<&str>) -> oneshot::Receiver<Result<Option<PathBuf>>>;
        fn can_select_mixed_files_and_dirs(&self) -> bool;
        fn reveal_path(&self, path: &Path);
        fn open_with_system(&self, path: &Path);
        fn on_quit(&self, callback: Box<dyn FnMut() -> bool>);
        fn on_reopen(&self, callback: Box<dyn FnMut()>);
        fn on_system_sleep(&self, callback: Box<dyn FnMut()>);
        fn on_system_wake(&self, callback: Box<dyn FnMut()>);
        fn on_app_lifecycle(&self, callback: Box<dyn FnMut(AppLifecyclePhase)>);
        fn on_memory_warning(&self, callback: Box<dyn FnMut()>);
        fn gestures(&self) -> Option<Rc<dyn PlatformGestures>>;
        fn set_menus(&self, menus: Vec<Menu>, keymap: &Keymap);
        fn get_menus(&self) -> Option<Vec<OwnedMenu>>;
        fn set_dock_menu(&self, menu: Vec<MenuItem>, keymap: &Keymap);
        fn perform_dock_menu_action(&self, action: usize);
        fn add_recent_document(&self, path: &Path);
        fn update_jump_list(&self, menus: Vec<MenuItem>, entries: Vec<SmallVec<[PathBuf; 2]>>) -> Task<Vec<SmallVec<[PathBuf; 2]>>>;
        fn on_app_menu_action(&self, callback: Box<dyn FnMut(&dyn Action)>);
        fn on_will_open_app_menu(&self, callback: Box<dyn FnMut()>);
        fn on_validate_app_menu_command(&self, callback: Box<dyn FnMut(&dyn Action) -> bool>);
        fn debug_state(&self) -> serde_json::Value;
        fn thermal_state(&self) -> ThermalState;
        fn on_thermal_state_change(&self, callback: Box<dyn FnMut()>);
        fn prevent_idle_sleep(&self, reason: &str) -> Task<Result<ActivityGuard>>;
        fn power_mode(&self) -> PowerMode;
        fn on_power_mode_change(&self, callback: Box<dyn FnMut()>);
        fn set_app_identity(&self, identifier: &str, name: &str);
        fn show_system_notification(&self, notification: SystemNotification);
        fn dismiss_system_notification(&self, tag: &str) -> Task<()>;
        fn on_system_notification_response(&self, callback: Box<dyn FnMut(SystemNotificationResponse)>);
        fn compositor_name(&self) -> &'static str;
        fn graphical_environment(&self) -> Option<GraphicalEnvironment>;
        fn app_path(&self) -> Result<PathBuf>;
        fn path_for_auxiliary_executable(&self, name: &str) -> Result<PathBuf>;
        fn set_cursor_style(&self, style: CursorStyle);
        fn hide_cursor_until_mouse_moves(&self);
        fn is_cursor_visible(&self) -> bool;
        fn should_auto_hide_scrollbars(&self) -> bool;
        #[cfg(target_os = "linux")]
        fn write_to_primary(&self, item: ClipboardItem);
        #[cfg(target_os = "macos")]
        fn read_from_find_pasteboard(&self) -> Option<ClipboardItem>;
        #[cfg(target_os = "macos")]
        fn write_to_find_pasteboard(&self, item: ClipboardItem);
        fn write_credentials(&self, url: &str, username: &str, password: &[u8]) -> Task<Result<()>>;
        #[cfg(target_os = "macos")]
        fn write_credentials_if_not_exists(&self, url: &str, username: &str, password: &[u8]) -> Task<Result<bool>>;
        fn read_credentials(&self, url: &str) -> Task<Result<Option<(String, Vec<u8>)>>>;
        fn delete_credentials(&self, url: &str) -> Task<Result<()>>;
        fn keyboard_layout(&self) -> Box<dyn PlatformKeyboardLayout>;
        fn keyboard_mapper(&self) -> Rc<dyn PlatformKeyboardMapper>;
        fn on_keyboard_layout_change(&self, callback: Box<dyn FnMut()>);
    }
}
