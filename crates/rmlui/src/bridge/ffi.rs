//! C ABI declarations matching libs/rmlui_bridge/zigcraft_rmlui.h.
//! Handles are opaque and have distinct types to keep calls type-checked.
use crate::drawing::Vertex;
use sdl3::sys::{events::SDL_Event, video::SDL_Window};
use std::ffi::{c_char, c_void};

#[repr(C)]
pub(super) struct Engine {
    _opaque: [u8; 0],
}
#[repr(C)]
pub(super) struct Context {
    _opaque: [u8; 0],
}
#[repr(C)]
pub(super) struct Document {
    _opaque: [u8; 0],
}

pub(super) type User = *mut c_void;
type Listener = unsafe extern "C" fn(User, *const c_char, *const c_char);

#[repr(C)]
pub(super) struct RenderCallbacks {
    pub user_data: User,
    pub compile_geometry:
        unsafe extern "C" fn(User, *const Vertex, usize, *const i32, usize) -> usize,
    pub render_geometry: unsafe extern "C" fn(User, usize, f32, f32, usize),
    pub release_geometry: unsafe extern "C" fn(User, usize),
    pub load_texture: unsafe extern "C" fn(User, *const c_char, *mut i32, *mut i32) -> usize,
    pub generate_texture: unsafe extern "C" fn(User, *const u8, usize, i32, i32) -> usize,
    pub release_texture: unsafe extern "C" fn(User, usize),
    pub enable_scissor: unsafe extern "C" fn(User, bool),
    pub set_scissor: unsafe extern "C" fn(User, i32, i32, i32, i32),
}

// SAFETY: all declarations use the bridge's fixed C calling convention and
// exact native scalar widths. Each function's preconditions are enforced by
// the owning runtime or frame in the parent module.
unsafe extern "C" {
    pub fn zigcraft_rmlui_init(callbacks: *const RenderCallbacks) -> *mut Engine;
    pub fn zigcraft_rmlui_destroy(engine: *mut Engine);
    pub fn zigcraft_rmlui_set_sdl_window(engine: *mut Engine, window: *mut SDL_Window);
    pub fn zigcraft_rmlui_load_font_face(path: *const c_char, fallback: bool) -> bool;
    pub fn zigcraft_rmlui_context_create(
        engine: *mut Engine,
        name: *const c_char,
        width: i32,
        height: i32,
    ) -> *mut Context;
    pub fn zigcraft_rmlui_context_destroy(engine: *mut Engine, context: *mut Context);
    pub fn zigcraft_rmlui_context_resize(context: *mut Context, width: i32, height: i32);
    pub fn zigcraft_rmlui_context_scale(context: *mut Context, pixels_per_dp: f32);
    pub fn zigcraft_rmlui_context_update(context: *mut Context) -> bool;
    pub fn zigcraft_rmlui_context_render(context: *mut Context) -> bool;
    pub fn zigcraft_rmlui_context_load_document(
        context: *mut Context,
        path: *const c_char,
    ) -> *mut Document;
    pub fn zigcraft_rmlui_document_show(document: *mut Document);
    pub fn zigcraft_rmlui_document_close(engine: *mut Engine, document: *mut Document);
    pub fn zigcraft_rmlui_document_set_inner_rml(
        document: *mut Document,
        id: *const c_char,
        text: *const c_char,
    ) -> bool;
    pub fn zigcraft_rmlui_document_set_class(
        document: *mut Document,
        id: *const c_char,
        name: *const c_char,
        active: bool,
    ) -> bool;
    pub fn zigcraft_rmlui_document_set_disabled(
        document: *mut Document,
        id: *const c_char,
        disabled: bool,
    ) -> bool;
    pub fn zigcraft_rmlui_document_get_value(
        document: *mut Document,
        id: *const c_char,
        output: *mut c_char,
        size: usize,
    ) -> usize;
    pub fn zigcraft_rmlui_document_set_value(
        document: *mut Document,
        id: *const c_char,
        value: *const c_char,
    ) -> bool;
    pub fn zigcraft_rmlui_document_focus(
        document: *mut Document,
        id: *const c_char,
        show_focus: bool,
    ) -> bool;
    pub fn zigcraft_rmlui_document_reveal(document: *mut Document, id: *const c_char);
    pub fn zigcraft_rmlui_context_has_focus(context: *mut Context, id: *const c_char) -> bool;
    pub fn zigcraft_rmlui_activate_focused_button(context: *mut Context) -> bool;
    pub fn zigcraft_rmlui_document_add_action(
        engine: *mut Engine,
        document: *mut Document,
        event_type: *const c_char,
        callback: Listener,
        data: User,
    ) -> User;
    pub fn zigcraft_rmlui_process_sdl_event(
        engine: *mut Engine,
        context: *mut Context,
        window: *mut SDL_Window,
        event: *const SDL_Event,
    ) -> bool;
}
