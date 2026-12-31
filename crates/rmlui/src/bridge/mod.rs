//! The only unsafe boundary. Engine owns context, context owns documents,
//! documents own listeners. Native callbacks reference the same-thread Rc
//! through shutdown. Frame borrows the SDL window and clears the native
//! pointer on every exit path, including early returns.
mod callbacks;
mod ffi;
mod input;

use crate::{documents::Update, drawing::Drawing};
use anyhow::{Context as _, Result, bail, ensure};
use ffi::*;
use std::{
    cell::RefCell,
    ffi::CString,
    path::Path,
    ptr::{NonNull, null_mut},
    rc::Rc,
    sync::{Mutex, MutexGuard, TryLockError},
};
use zc_platform::Window;

static GLOBAL: Mutex<()> = Mutex::new(());

pub(super) struct Runtime {
    engine: NonNull<Engine>,
    context: Option<NonNull<Context>>,
    document: Option<NonNull<Document>>,
    drawing: Rc<RefCell<Drawing>>,
    extent: [u32; 2],
    scale: f32,
    _exclusive: MutexGuard<'static, ()>,
}

pub(super) struct Frame<'a> {
    runtime: &'a mut Runtime,
    window: Option<&'a Window>,
}

fn path_string(path: &Path) -> Result<CString> {
    Ok(CString::new(
        path.to_str().context("RmlUi requires UTF-8 asset paths")?,
    )?)
}

impl Runtime {
    pub fn new(assets: &Path, drawing: Rc<RefCell<Drawing>>) -> Result<Self> {
        let exclusive = match GLOBAL.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => bail!("an RmlUi runtime is already open"),
        };
        let font = path_string(&assets.join("fonts/Inter-Regular.ttf"))?;
        let table = callbacks::table(&drawing);
        // SAFETY: the process-global lock excludes concurrent RmlUi use. The
        // bridge copies the callback table. Its user_data points into the Rc
        // moved into Runtime and therefore stays valid through destruction.
        let engine =
            NonNull::new(unsafe { zigcraft_rmlui_init(&table) }).context("initialize RmlUi")?;
        let runtime = Self {
            engine,
            drawing,
            context: None,
            document: None,
            extent: [0, 0],
            scale: 0.,
            _exclusive: exclusive,
        };
        // SAFETY: the engine is initialized and the UTF-8 path is valid
        // through the synchronous font load. Partial failures drop Runtime.
        let success = unsafe { zigcraft_rmlui_load_font_face(font.as_ptr(), false) };
        ensure!(success, "load RmlUi font");
        Ok(runtime)
    }

    pub fn begin<'a>(
        &'a mut self,
        window: Option<&'a Window>,
        extent: [u32; 2],
        scale: f32,
    ) -> Result<Frame<'a>> {
        let [width, height] = extent.map(|v| i32::try_from(v).unwrap_or(0));
        ensure!(width > 0 && height > 0, "invalid RmlUi extent");
        let mut frame = Frame {
            runtime: self,
            window,
        };
        let engine = frame.runtime.engine.as_ptr();
        let pointer = window.map_or(null_mut(), Window::raw);
        // SAFETY: Frame holds the only mutable runtime borrow and the shared
        // window borrow. Its destructor clears the pointer before either ends.
        unsafe {
            zigcraft_rmlui_set_sdl_window(engine, pointer);
        }
        if frame.runtime.context.is_none() {
            // SAFETY: this live engine has no context and copies the name.
            let context =
                unsafe { zigcraft_rmlui_context_create(engine, c"menus".as_ptr(), width, height) };
            frame.runtime.context = Some(NonNull::new(context).context("create menu context")?);
        }
        if extent != frame.runtime.extent {
            // SAFETY: context initialization succeeded above.
            unsafe {
                zigcraft_rmlui_context_resize(frame.context(), width, height);
            }
            frame.runtime.extent = extent;
        }
        frame.update_scale(scale);
        Ok(frame)
    }

    fn close_document(&mut self) {
        if let Some(document) = self.document.take() {
            // SAFETY: take enforces a single close. Closing removes document
            // listeners before RmlUi disposes their target elements.
            unsafe {
                zigcraft_rmlui_document_close(self.engine.as_ptr(), document.as_ptr());
            }
        }
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        self.close_document();
        // SAFETY: the lock and callback Rc remain live through both calls.
        // The native bridge owns context and engine memory and frees it once.
        unsafe {
            if let Some(ctx) = self.context.take() {
                zigcraft_rmlui_context_destroy(self.engine.as_ptr(), ctx.as_ptr());
            }
            zigcraft_rmlui_destroy(self.engine.as_ptr());
        }
    }
}

impl Drop for Frame<'_> {
    fn drop(&mut self) {
        // SAFETY: runtime is still exclusively borrowed and cannot drop before
        // this frame. No borrowed SDL pointer survives the frame.
        unsafe {
            zigcraft_rmlui_set_sdl_window(self.runtime.engine.as_ptr(), null_mut());
        }
    }
}

impl Frame<'_> {
    fn context(&self) -> *mut Context {
        self.runtime
            .context
            .expect("frame requires a context")
            .as_ptr()
    }

    fn document(&self) -> Result<*mut Document> {
        Ok(self
            .runtime
            .document
            .context("RmlUi document is closed")?
            .as_ptr())
    }

    pub fn open(&mut self, path: &Path) -> Result<()> {
        let file = path_string(path)?;
        self.runtime.close_document();
        // SAFETY: this frame owns a valid context and the file path remains
        // live while RmlUi reads the document synchronously.
        let document =
            unsafe { zigcraft_rmlui_context_load_document(self.context(), file.as_ptr()) };
        self.runtime.document = Some(
            NonNull::new(document)
                .with_context(|| format!("load menu document {}", path.display()))?,
        );
        let user = callbacks::table(&self.runtime.drawing).user_data;
        // SAFETY: document belongs to engine. The listener lifetime is
        // bounded by close_document, before the referenced Rc is released.
        let listener = unsafe {
            zigcraft_rmlui_document_add_action(
                self.runtime.engine.as_ptr(),
                document,
                c"click".as_ptr(),
                callbacks::click,
                user,
            )
        };
        ensure!(!listener.is_null(), "register RmlUi click listener");
        // SAFETY: loading and listener registration succeeded above.
        unsafe {
            zigcraft_rmlui_document_show(document);
        }
        Ok(())
    }

    pub fn value(&self, id: &str) -> Result<String> {
        let document = self.document()?;
        let id = CString::new(id)?;
        // Read the whole paste before validation. The bridge returns the full
        // byte length even when the stack buffer only holds a prefix.
        let read = |buf: &mut [u8]| unsafe {
            // SAFETY: the document, element id and writable buffer are live
            // for the call. The bridge copies at most buf.len() - 1 bytes.
            zigcraft_rmlui_document_get_value(
                document,
                id.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
            )
        };
        let mut buf = [0_u8; 1024];
        let length = read(&mut buf);
        if length < buf.len() {
            return Ok(std::str::from_utf8(&buf[..length])?.to_owned());
        }
        let mut full = vec![0; length + 1];
        ensure!(read(&mut full) == length, "RmlUi value changed during read");
        full.truncate(length);
        Ok(String::from_utf8(full)?)
    }

    pub fn apply(&mut self, change: &Update) -> Result<()> {
        let document = self.document()?;
        let (id, success) = match change {
            Update::Inner(id, html) => {
                let element = CString::new(*id)?;
                let html = CString::new(html.as_str())?;
                // SAFETY: live document, valid element and markup for the call.
                (id, unsafe {
                    zigcraft_rmlui_document_set_inner_rml(document, element.as_ptr(), html.as_ptr())
                })
            }
            Update::Value(id, value) => {
                // Avoid resetting the caret when the client echoes an edit.
                if self.value(id)? == *value {
                    return Ok(());
                }
                let element = CString::new(*id)?;
                let value = CString::new(value.as_str())?;
                // SAFETY: live document, valid control ID and value for the call.
                (id, unsafe {
                    zigcraft_rmlui_document_set_value(document, element.as_ptr(), value.as_ptr())
                })
            }
            Update::Class(id, class, active) => {
                let element = CString::new(*id)?;
                let class = CString::new(*class)?;
                // SAFETY: live document, valid element and class for the call.
                (id, unsafe {
                    zigcraft_rmlui_document_set_class(
                        document,
                        element.as_ptr(),
                        class.as_ptr(),
                        *active,
                    )
                })
            }
            Update::Disabled(id, disabled) => {
                let element = CString::new(*id)?;
                // SAFETY: live document and valid control ID for the call.
                (id, unsafe {
                    zigcraft_rmlui_document_set_disabled(document, element.as_ptr(), *disabled)
                })
            }
        };
        ensure!(success, "RmlUi element {id} is missing or invalid");
        Ok(())
    }

    pub fn focus(&mut self, id: &str) -> Result<()> {
        let document = self.document()?;
        let element = CString::new(id)?;
        // SAFETY: live document and valid element ID through this call.
        unsafe {
            zigcraft_rmlui_document_focus(document, element.as_ptr(), false);
        }
        Ok(())
    }

    pub fn reveal(&mut self, id: &str) -> Result<()> {
        let document = self.document()?;
        let element = CString::new(id)?;
        // SAFETY: the live document and element id are borrowed only for this call.
        unsafe { zigcraft_rmlui_document_reveal(document, element.as_ptr()) }
        Ok(())
    }

    pub fn update(&mut self) -> Result<()> {
        // SAFETY: a live context is held exclusively by this frame.
        let success = unsafe { zigcraft_rmlui_context_update(self.context()) };
        ensure!(success, "update RmlUi context");
        Ok(())
    }

    pub fn render(&mut self) -> Result<()> {
        // SAFETY: the context and user_data remain live through synchronous
        // rendering. No Rust borrow of Drawing is held during native calls.
        let success = unsafe { zigcraft_rmlui_context_render(self.context()) };
        ensure!(success, "render RmlUi context");
        Ok(())
    }
}
