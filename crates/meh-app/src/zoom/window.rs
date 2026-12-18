use super::{Zoom, passed_on};
use futures_channel::oneshot;
use gpui_kit::*;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle as RawHandle,
};
use std::{any::Any, ffi::c_void, path::Path, ptr::NonNull, rc::Rc, sync::Arc};

pub struct Zoomed {
    pub real: Box<dyn PlatformWindow>,
    pub zoom: Zoom,
}

impl HasWindowHandle for Zoomed {
    fn window_handle(&self) -> Result<RawHandle<'_>, HandleError> {
        self.real.window_handle()
    }
}

impl HasDisplayHandle for Zoomed {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        self.real.display_handle()
    }
}

#[deny(clippy::missing_trait_methods)]
impl PlatformWindow for Zoomed {
    fn scale_factor(&self) -> f32 {
        self.real.scale_factor() * self.zoom.get()
    }

    fn content_size(&self) -> Size<Pixels> {
        self.zoom.size_inside(self.real.content_size())
    }

    fn visual_viewport_bounds(&self) -> Bounds<Pixels> {
        let Bounds { origin, size } = self.real.visual_viewport_bounds();
        Bounds::new(self.zoom.inside(origin), self.zoom.size_inside(size))
    }

    fn mouse_position(&self) -> Point<Pixels> {
        self.zoom.inside(self.real.mouse_position())
    }

    fn insets(&self) -> WindowInsets {
        self.zoom.insets_inside(self.real.insets())
    }

    fn on_insets_changed(&self, mut callback: Box<dyn FnMut(WindowInsets)>) {
        let zoom = self.zoom.clone();
        self.real
            .on_insets_changed(Box::new(move |insets| callback(zoom.insets_inside(insets))));
    }

    fn on_input(&self, mut callback: Box<dyn FnMut(PlatformInput) -> DispatchEventResult>) {
        let zoom = self.zoom.clone();
        self.real
            .on_input(Box::new(move |input| callback(zoom.input_inside(input))));
    }

    fn on_resize(&self, mut callback: Box<dyn FnMut(Size<Pixels>, f32)>) {
        let zoom = self.zoom.clone();
        self.real.on_resize(Box::new(move |size, scale| {
            callback(zoom.size_inside(size), scale * zoom.get());
        }));
    }

    unsafe fn attach_native_view(
        &self,
        id: NativeViewId,
        view: NonNull<c_void>,
    ) -> Option<Box<dyn Any>> {
        unsafe { self.real.attach_native_view(id, view) }
    }

    fn on_hit_test_native_view(
        &self,
        mut callback: Box<dyn FnMut(Point<Pixels>) -> Option<NativeViewId>>,
    ) {
        let zoom = self.zoom.clone();
        self.real
            .on_hit_test_native_view(Box::new(move |at| callback(zoom.inside(at))));
    }

    fn resize(&mut self, size: Size<Pixels>) {
        let zoom = self.zoom.get();
        self.real.resize(size.map(|side| side * zoom));
    }

    fn show_window_menu(&self, position: Point<Pixels>) {
        let zoom = self.zoom.get();
        self.real.show_window_menu(position.map(|side| side * zoom));
    }

    fn update_ime_position(&self, bounds: Bounds<Pixels>) {
        self.real.update_ime_position(self.zoom.outside(bounds));
    }

    fn set_input_region(&self, region: Option<&[Bounds<Pixels>]>) {
        let region: Option<Vec<_>> =
            region.map(|all| all.iter().map(|area| self.zoom.outside(*area)).collect());
        self.real.set_input_region(region.as_deref());
    }

    fn set_exclusive_zone(&self, zone: Pixels) {
        self.real.set_exclusive_zone(zone * self.zoom.get());
    }

    fn set_client_inset(&self, inset: Pixels) {
        self.real.set_client_inset(inset * self.zoom.get());
    }

    fn set_client_corner_radii(&self, radii: Corners<Pixels>) {
        let zoom = self.zoom.get();
        self.real
            .set_client_corner_radii(radii.map(|radius| *radius * zoom));
    }

    passed_on! {
        fn bounds(&self) -> Bounds<Pixels>;
        fn is_maximized(&self) -> bool;
        fn window_bounds(&self) -> WindowBounds;
        fn on_visual_viewport_changed(&self, callback: Box<dyn FnMut()>);
        fn prepare_frame(&self) -> bool;
        fn appearance(&self) -> WindowAppearance;
        fn display(&self) -> Option<Rc<dyn PlatformDisplay>>;
        fn modifiers(&self) -> Modifiers;
        fn capslock(&self) -> Capslock;
        fn set_input_handler(&mut self, input_handler: PlatformInputHandler);
        fn take_input_handler(&mut self) -> Option<PlatformInputHandler>;
        fn set_text_input_configuration(&mut self, configuration: TextInputConfiguration);
        fn prompt(&self, level: PromptLevel, msg: &str, detail: Option<&str>, answers: &[PromptButton]) -> Option<oneshot::Receiver<usize>>;
        fn activate(&self);
        fn request_attention(&self);
        fn is_active(&self) -> bool;
        fn visibility(&self) -> WindowVisibility;
        fn is_hovered(&self) -> bool;
        fn background_appearance(&self) -> WindowBackgroundAppearance;
        fn set_title(&mut self, title: &str);
        fn set_background_appearance(&self, background_appearance: WindowBackgroundAppearance);
        fn minimize(&self);
        fn zoom(&self);
        fn toggle_fullscreen(&self);
        fn is_fullscreen(&self) -> bool;
        fn debug_state(&self) -> serde_json::Value;
        fn frame_waker(&self) -> Option<Rc<dyn Fn()>>;
        fn on_request_frame(&self, callback: Box<dyn FnMut(RequestFrameOptions)>);
        fn on_active_status_change(&self, callback: Box<dyn FnMut(bool)>);
        fn on_visibility_change(&self, callback: Box<dyn FnMut(WindowVisibility)>);
        fn on_hover_status_change(&self, callback: Box<dyn FnMut(bool)>);
        fn on_moved(&self, callback: Box<dyn FnMut()>);
        fn on_display_changed(&self, callback: Box<dyn FnMut()>);
        fn on_should_close(&self, callback: Box<dyn FnMut() -> bool>);
        fn on_hit_test_window_control(&self, callback: Box<dyn FnMut() -> Option<WindowControlArea>>);
        fn on_close(&self, callback: Box<dyn FnOnce()>);
        fn set_focused_native_view(&self, id: Option<NativeViewId>);
        fn on_native_view_focused(&self, callback: Box<dyn FnMut(NativeViewId)>);
        fn on_key_down_before_native_view(&self, callback: Box<dyn FnMut(KeyDownEvent) -> bool>);
        fn on_appearance_changed(&self, callback: Box<dyn FnMut()>);
        fn on_button_layout_changed(&self, callback: Box<dyn FnMut()>);
        fn draw(&self, scene: &Scene);
        fn schedule_frame(&self);
        fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas>;
        fn is_subpixel_rendering_supported(&self) -> bool;
        fn get_title(&self) -> String;
        fn tabbed_windows(&self) -> Option<Vec<SystemWindowTab>>;
        fn tab_bar_visible(&self) -> bool;
        fn set_edited(&mut self, edited: bool);
        fn set_document_path(&self, path: Option<&Path>);
        fn can_preview_files(&self) -> bool;
        fn preview_file(&self, path: &Path, dismiss_keystrokes: Vec<KeybindingKeystroke>);
        fn toggle_simple_fullscreen(&self);
        fn is_simple_fullscreen(&self) -> bool;
        #[cfg(target_os = "macos")]
        fn set_traffic_light_position(&self, position: Point<Pixels>);
        #[cfg(target_os = "macos")]
        fn set_native_titlebar_visibility(&self, visible: bool);
        fn show_character_palette(&self);
        fn titlebar_double_click(&self, is_resizable: bool, is_minimizable: bool);
        fn on_move_tab_to_new_window(&self, callback: Box<dyn FnMut()>);
        fn on_merge_all_windows(&self, callback: Box<dyn FnMut()>);
        fn on_select_previous_tab(&self, callback: Box<dyn FnMut()>);
        fn on_select_next_tab(&self, callback: Box<dyn FnMut()>);
        fn on_toggle_tab_bar(&self, callback: Box<dyn FnMut()>);
        fn merge_all_windows(&self);
        fn move_tab_to_new_window(&self);
        fn toggle_window_tab_overview(&self);
        fn set_tabbing_identifier(&self, identifier: Option<String>);
        fn native_window_state(&self) -> Option<Vec<u8>>;
        fn restore_native_window_state(&self, state: &[u8]);
        #[cfg(target_os = "windows")]
        fn get_raw_handle(&self) -> windows::Win32::Foundation::HWND;
        fn inner_window_bounds(&self) -> WindowBounds;
        fn request_decorations(&self, decorations: WindowDecorations);
        fn start_window_move(&self);
        fn can_start_external_drag(&self) -> bool;
        fn start_external_drag(&self, payload: &ExternalDragPayload) -> bool;
        fn start_window_resize(&self, edge: ResizeEdge);
        #[cfg(target_os = "linux")]
        fn set_exclusive_edge(&self, edge: layer_shell::Anchor);
        fn window_decorations(&self) -> Decorations;
        fn set_app_id(&mut self, app_id: &str);
        fn map_window(&mut self) -> Result<()>;
        fn window_controls(&self) -> WindowControls;
        fn gpu_specs(&self) -> Option<GpuSpecs>;
        fn set_back_handler(&self, callback: Box<dyn FnMut()>);
        fn set_back_enabled(&self, enabled: bool);
        fn show_soft_keyboard(&self);
        fn hide_soft_keyboard(&self);
        fn text_input_state_changed(&self, change: TextInputStateChange);
        fn play_system_bell(&self);
        fn a11y_init(&self, callbacks: A11yCallbacks);
        fn a11y_tree_update(&self, tree_update: accesskit::TreeUpdate);
        fn a11y_update_window_bounds(&self);
    }
}
