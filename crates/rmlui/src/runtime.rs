use crate::{Action, Modal, Page, bridge::Runtime, documents::Layout, drawing::Drawing};
use anyhow::{Context, Result};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};
use zc_platform::{InputFrame, Window};
use zc_renderer::{Backend, Renderer, Ui};

/// One process-global native runtime. Construct, render and drop on the
/// application's SDL thread. No window, renderer or frame pointer is retained.
pub struct RmlUi {
    bridge: Runtime,
    drawing: Rc<RefCell<Drawing>>,
    documents: PathBuf,
    page: Option<Page>,
    layout: Layout,
    scale: f32,
}

impl RmlUi {
    pub fn new(assets: &Path) -> Result<Self> {
        let assets = assets.canonicalize().context("resolve RmlUi asset root")?;
        let documents = assets.join("ui/rmlui");
        let drawing = Rc::new(RefCell::new(Drawing::default()));
        drawing.borrow_mut().assets = assets.clone();
        let bridge = Runtime::new(&assets, drawing.clone())?;
        Ok(Self {
            bridge,
            drawing,
            documents,
            page: None,
            layout: Layout::default(),
            scale: 1.,
        })
    }

    /// User preference multiplies the actual display density. The native
    /// context still receives physical pixel coordinates for hit testing.
    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale.clamp(0.5, 2.);
    }

    /// Reopen the document on the next menu entry, even if its snapshot is
    /// identical to the last one shown before gameplay resumed.
    pub fn leave_menu(&mut self) {
        self.page = None;
    }

    /// Append geometry to the caller's existing UI stream. A changed model
    /// patches only changed document nodes, preserving native input focus,
    /// text selection and scroll state between frames.
    pub fn render<B: Backend>(
        &mut self,
        page: &Page,
        input: &InputFrame,
        window: Option<&Window>,
        renderer: &mut Renderer<B>,
        ui: &mut Ui,
    ) -> Result<Vec<Action>> {
        let extent = renderer.extent();
        if extent.contains(&0) {
            return Ok(Vec::new());
        }
        self.drawing.borrow_mut().begin(extent);
        let mut frame = self.bridge.begin(window, extent, self.scale)?;
        if self.page.as_ref() != Some(page) {
            let origin = self.page.as_ref().map_or(0, Page::home_origin);
            let document = page.document();
            if self
                .page
                .as_ref()
                .is_none_or(|previous| previous.document() != document)
            {
                self.page = None;
                self.layout = Layout::default();
                frame.open(&self.documents.join(document))?;
            }
            let layout = page.layout();
            for update in &layout.updates {
                if !self.layout.updates.contains(update) {
                    frame.apply(update)?;
                }
            }
            // Resolve layout before hit testing, including on the very first
            // frame of a tab change, modal or newly opened page.
            frame.update()?;
            if matches!(page, Page::Home) {
                frame.focus(crate::HOME[origin].0)?;
            } else if let Page::Library {
                selected: Some(i),
                modal: None,
                ..
            } = page
                && !matches!(&self.page, Some(Page::Library {selected: Some(old), modal: None, ..}) if i == old)
            {
                // Selection follows arrows and the d-pad, independently of Tab focus.
                frame.reveal(&format!("select-{i}"))?;
            } else if let (Some(Page::Settings { tab: old, .. }), Page::Settings { tab, .. }) =
                (&self.page, page)
                && old != tab
                && let Some(id) = crate::documents::TABS.get(*tab)
            {
                frame.focus(id)?;
            } else if layout.focus != self.layout.focus
                && let Some(id) = layout.focus
            {
                frame.focus(id)?;
            }
            self.page = Some(page.clone());
            self.layout = layout;
        }
        let mut actions = frame.input(page, input)?;
        frame.update()?;
        // A click or Enter may commit a value edited in this same frame.
        // Present values to the model before its submit action.
        let mut fields = Vec::new();
        match page {
            Page::Create {
                step: 0,
                name,
                seed,
                ..
            } => {
                let edited_name = frame.value("world-name")?;
                let edited_seed = frame.value("world-seed")?;
                if *name != edited_name {
                    fields.push(Action::Name(edited_name));
                }
                if *seed != edited_seed {
                    fields.push(Action::Seed(edited_seed));
                }
            }
            Page::Library {
                modal: Some(Modal::Rename(name)),
                ..
            } => {
                let edited = frame.value("rename-input")?;
                if *name != edited {
                    fields.push(Action::RenameText(edited));
                }
            }
            _ => {}
        }
        fields.append(&mut actions);
        frame.render()?;
        drop(frame);
        self.drawing.borrow_mut().append(renderer, ui)?;
        Ok(fields)
    }

    /// Explicitly release uploaded resources when switching UI implementations
    /// while retaining the same renderer. Renderer destruction also frees them.
    pub fn shutdown<B: Backend>(self, renderer: &mut Renderer<B>) {
        self.drawing.borrow_mut().release_all(renderer);
    }
}
