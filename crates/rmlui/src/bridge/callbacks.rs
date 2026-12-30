//! No Rust panic may unwind into C++. No borrowed C++ data leaves a callback.
//! The context, render callbacks, and the Rc that owns Drawing are all bound
//! to the thread which constructed Runtime.
use super::ffi::{RenderCallbacks, User};
use crate::drawing::{Drawing, Vertex};
use anyhow::{Result, anyhow, ensure};
use std::cell::RefCell;
use std::ffi::{CStr, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

pub(super) fn table(drawing: &Rc<RefCell<Drawing>>) -> RenderCallbacks {
    RenderCallbacks {
        user_data: Rc::as_ptr(drawing).cast_mut().cast(),
        compile_geometry,
        render_geometry,
        release_geometry,
        load_texture,
        generate_texture,
        release_texture,
        enable_scissor,
        set_scissor,
    }
}

fn with_state<T: Default>(user: User, function: impl FnOnce(&mut Drawing) -> Result<T>) -> T {
    // SAFETY: this private adapter is called only via callbacks registered
    // with table(). Runtime retains the Rc until after native shutdown.
    let Some(state) = (unsafe { user.cast::<RefCell<Drawing>>().as_ref() }) else {
        return T::default();
    };
    let Ok(mut state) = state.try_borrow_mut() else {
        return T::default();
    };
    match catch_unwind(AssertUnwindSafe(|| function(&mut state))) {
        Ok(Ok(value)) => value,
        failure => {
            let error = match failure {
                Ok(Err(e)) => e,
                _ => anyhow!("RmlUi render callback panicked"),
            };
            state.error.get_or_insert(error);
            T::default()
        }
    }
}

unsafe fn readable<'a, T>(data: *const T, len: usize) -> Result<&'a [T]> {
    if len == 0 {
        return Ok(&[]);
    }
    ensure!(
        !data.is_null() && data.is_aligned() && len <= isize::MAX as usize / size_of::<T>(),
        "invalid RmlUi span"
    );
    // SAFETY: the C++ bridge supplies initialized, contiguous Rml::Span data
    // readable for the callback. Null, alignment, and size were checked above.
    Ok(unsafe { std::slice::from_raw_parts(data, len) })
}

unsafe extern "C" fn compile_geometry(
    user: User,
    vertices: *const Vertex,
    n: usize,
    indices: *const i32,
    m: usize,
) -> usize {
    with_state(user, |drawing| {
        // SAFETY: both spans live through this synchronous callback. The C++
        // static assertions and Rust layout assertions check the vertex ABI.
        let (vertices, indices) = unsafe { (readable(vertices, n)?, readable(indices, m)?) };
        drawing.compile(vertices, indices)
    })
}

unsafe extern "C" fn render_geometry(user: User, geometry: usize, x: f32, y: f32, texture: usize) {
    with_state(user, |drawing| drawing.draw(geometry, [x, y], texture));
}

unsafe extern "C" fn release_geometry(user: User, geometry: usize) {
    with_state(user, |drawing| {
        drawing.release_geometry(geometry);
        Ok(())
    });
}

unsafe extern "C" fn load_texture(
    user: User,
    source: *const c_char,
    w: *mut i32,
    h: *mut i32,
) -> usize {
    with_state(user, |drawing| {
        ensure!(
            !source.is_null() && !w.is_null() && !h.is_null(),
            "null RmlUi texture argument"
        );
        // SAFETY: source is Rml::String::c_str(), valid for this callback.
        let source = unsafe { CStr::from_ptr(source) }.to_str()?;
        let (id, width, height) = match drawing.load(source) {
            Ok(loaded) => loaded,
            Err(error) => {
                tracing::warn!(%error, %source, "RmlUi image unavailable");
                (0, 0, 0)
            }
        };
        // SAFETY: both outputs point at writable members of the bridge's
        // Vector2i dimensions argument and have been checked for null.
        unsafe {
            *w = width;
            *h = height;
        }
        Ok(id)
    })
}

unsafe extern "C" fn generate_texture(
    user: User,
    pixels: *const u8,
    size: usize,
    w: i32,
    h: i32,
) -> usize {
    with_state(user, |drawing| {
        // SAFETY: points to the bridge's texture span. generate copies the
        // validated pixels before the native caller can reuse this memory.
        drawing.generate(unsafe { readable(pixels, size)? }, w, h)
    })
}

unsafe extern "C" fn release_texture(user: User, id: usize) {
    with_state(user, |drawing| {
        drawing.release_texture(id);
        Ok(())
    });
}

unsafe extern "C" fn enable_scissor(user: User, enabled: bool) {
    with_state(user, |drawing| {
        drawing.clipping = enabled;
        Ok(())
    });
}

unsafe extern "C" fn set_scissor(user: User, x: i32, y: i32, w: i32, h: i32) {
    with_state(user, |drawing| {
        drawing.scissor = [x, y, w, h];
        Ok(())
    });
}

pub(super) unsafe extern "C" fn click(user: User, _: *const c_char, target: *const c_char) {
    with_state(user, |drawing| {
        if !target.is_null() {
            // SAFETY: the listener supplies a NUL-terminated element ID for
            // this callback. Store a Rust copy before returning.
            let id = unsafe { CStr::from_ptr(target) }.to_str()?;
            drawing.clicks.push(id.into());
        }
        Ok(())
    });
}
