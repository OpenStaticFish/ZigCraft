//! RmlUi supplies premultiplied indexed geometry. The game UI consumes
//! ordered triangles and straight-alpha textures. All bridge-owned bytes
//! are copied before returning and GPU work stays on the renderer owner.

use anyhow::{Context, Result, ensure};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use zc_renderer::{Backend, Renderer, TextureId, Ui, UiVertex};

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Vertex {
    position: [f32; 2],
    color: [u8; 4],
    uv: [f32; 2],
}

const _: () = {
    assert!(size_of::<Vertex>() == 20);
    assert!(align_of::<Vertex>() == 4);
    assert!(std::mem::offset_of!(Vertex, color) == 8);
    assert!(std::mem::offset_of!(Vertex, uv) == 12);
};

fn straight([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    if a == 0 {
        return [0; 4];
    }
    let channel = |c: u8| {
        let a = u16::from(a);
        ((u16::from(c) * 255 + a / 2) / a).min(255) as u8
    };
    [channel(r), channel(g), channel(b), a]
}

impl Vertex {
    fn ui(self) -> UiVertex {
        UiVertex {
            position: self.position,
            color: UiVertex::linear_rgba(straight(self.color)),
            uv: self.uv,
        }
    }
}

fn clip([x, y, w, h]: [i32; 4], [width, height]: [u32; 2]) -> [u32; 4] {
    let axis = |pos: i32, len: i32, extent: u32| {
        let lo = (pos.max(0) as u32).min(extent);
        let hi = (pos.saturating_add(len).max(0) as u32).min(extent);
        (lo, hi.saturating_sub(lo))
    };
    let (x, w) = axis(x, w, width);
    let (y, h) = axis(y, h, height);
    [x, y, w, h]
}

struct Upload {
    id: TextureId,
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Drawing {
    pub assets: PathBuf,
    pub clicks: Vec<String>,
    pub error: Option<anyhow::Error>,
    pub scissor: [i32; 4],
    pub clipping: bool,
    extent: [u32; 2],
    geometries: HashMap<usize, Vec<UiVertex>>,
    next_handle: usize,
    live: HashSet<TextureId>,
    uploads: VecDeque<Upload>,
    releases: Vec<TextureId>,
    ui: Ui,
}

impl Drawing {
    pub fn begin(&mut self, extent: [u32; 2]) {
        self.ui.clear();
        self.clicks.clear();
        self.clipping = false;
        self.extent = extent;
    }

    pub fn compile(&mut self, vertices: &[Vertex], indices: &[i32]) -> Result<usize> {
        ensure!(
            !indices.is_empty() && indices.len().is_multiple_of(3),
            "incomplete RmlUi triangles"
        );
        let triangles = indices
            .iter()
            .map(|&index| {
                let v = vertices
                    .get(index as usize)
                    .context("invalid RmlUi vertex index")?;
                ensure!(
                    v.position.into_iter().chain(v.uv).all(f32::is_finite),
                    "non-finite RmlUi vertex"
                );
                Ok(v.ui())
            })
            .collect::<Result<Vec<_>>>()?;
        self.next_handle = self
            .next_handle
            .checked_add(1)
            .context("RmlUi geometry handles exhausted")?;
        self.geometries.insert(self.next_handle, triangles);
        Ok(self.next_handle)
    }

    pub fn draw(&mut self, handle: usize, translation: [f32; 2], texture: usize) -> Result<()> {
        let vertices = self
            .geometries
            .get(&handle)
            .context("missing RmlUi geometry")?;
        ensure!(
            translation.into_iter().all(f32::is_finite),
            "non-finite RmlUi translation"
        );
        let id = TextureId(u32::try_from(texture)?);
        ensure!(
            id == TextureId::WHITE || self.live.contains(&id),
            "unknown RmlUi texture"
        );
        let scissor = self.clipping.then(|| clip(self.scissor, self.extent));
        if matches!(scissor, Some([_, _, 0, _] | [_, _, _, 0])) {
            return Ok(());
        }
        let start = self.ui.vertices.len();
        self.ui.draw(id, vertices, scissor);
        for v in &mut self.ui.vertices[start..] {
            v.position[0] += translation[0];
            v.position[1] += translation[1];
        }
        Ok(())
    }

    pub fn release_geometry(&mut self, handle: usize) {
        self.geometries.remove(&handle);
    }

    pub fn generate(&mut self, pixels: &[u8], width: i32, height: i32) -> Result<usize> {
        ensure!(
            (1..=8192).contains(&width) && (1..=8192).contains(&height),
            "invalid RmlUi texture extent"
        );
        ensure!(
            pixels.len() == width as usize * height as usize * 4,
            "truncated RmlUi texture"
        );
        let bytes = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&pixel| straight(pixel))
            .collect();
        self.enqueue(width as u32, height as u32, bytes)
    }

    pub fn load(&mut self, source: &str) -> Result<(usize, i32, i32)> {
        let requested = Path::new(source);
        let path = if requested.is_absolute() {
            requested.canonicalize()?
        } else {
            self.assets
                .join("ui/rmlui")
                .join(requested)
                .canonicalize()?
        };
        ensure!(
            path.starts_with(&self.assets),
            "RmlUi image outside the asset directory"
        );
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(256 * 1024 * 1024);
        let mut reader = image::ImageReader::open(path)?.with_guessed_format()?;
        reader.limits(limits);
        let image = reader.decode()?.into_rgba8();
        let (width, height) = image.dimensions();
        let handle = self.enqueue(width, height, image.into_raw())?;
        Ok((handle, width as i32, height as i32))
    }

    fn enqueue(&mut self, width: u32, height: u32, bytes: Vec<u8>) -> Result<usize> {
        // The renderer reserves 0..16. Keep this range separate from the
        // small integer IDs used by the other menu implementation.
        static NEXT: AtomicU32 = AtomicU32::new(0x1000_0000);
        let id = TextureId(
            NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .ok()
                .context("RmlUi texture handles exhausted")?,
        );
        self.live.insert(id);
        self.uploads.push_back(Upload {
            id,
            width,
            height,
            bytes,
        });
        Ok(id.0 as usize)
    }

    pub fn release_texture(&mut self, handle: usize) {
        if let Ok(id) = u32::try_from(handle) {
            self.releases.push(TextureId(id));
        }
    }

    pub fn append<B: Backend>(&mut self, renderer: &mut Renderer<B>, ui: &mut Ui) -> Result<()> {
        if let Some(error) = self.error.take() {
            return Err(error);
        }
        // Leave an unsuccessful upload at the front for retry. A texture
        // released after being drawn still lives through this submission.
        while let Some(upload) = self.uploads.front() {
            renderer.set_texture(upload.id, upload.width, upload.height, &upload.bytes)?;
            self.uploads.pop_front();
        }
        self.releases.retain(|&id| {
            if self.ui.batches.iter().any(|batch| batch.texture == id) {
                return true;
            }
            if self.live.remove(&id) {
                renderer.remove_texture(id);
            }
            false
        });
        for batch in &self.ui.batches {
            let offset = batch.first as usize;
            ui.draw(
                batch.texture,
                &self.ui.vertices[offset..offset + batch.count as usize],
                batch.scissor,
            );
        }
        Ok(())
    }

    pub fn release_all<B: Backend>(&mut self, renderer: &mut Renderer<B>) {
        for id in self.live.drain() {
            renderer.remove_texture(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_validation_and_clipping_are_independent_of_the_backend() {
        let mut state = Drawing::default();
        state.begin([1280, 720]);
        let vertex = Vertex {
            color: [128, 64, 32, 128],
            ..Default::default()
        };
        for indices in [[0, -1, 2], [0, 1, 3]] {
            assert!(state.compile(&[vertex; 3], &indices).is_err());
        }
        let handle = state.compile(&[vertex; 3], &[0, 1, 2]).unwrap();
        state.scissor = [-20, 10, 100, 30];
        state.clipping = true;
        state.draw(handle, [3., 6.], 0).unwrap();
        assert_eq!(state.ui.batches[0].scissor, Some([0, 10, 80, 30]));
        assert_eq!(state.ui.vertices[0].position, [3., 6.]);
        let [r, g, b, a] = state.ui.vertices[0].color;
        assert_eq!([r, a], [1., 128. / 255.]);
        assert!((g - 0.21586).abs() < 1e-5 && (b - 0.05127).abs() < 1e-5);
        state.clipping = false;
        state.draw(handle, [0., 0.], 0).unwrap();
        assert_eq!(state.ui.batches[1].scissor, None);
        assert_eq!(state.ui.vertices[3].position, [0., 0.]);
        state.release_geometry(handle);
        assert!(state.draw(handle, [0., 0.], 0).is_err());
    }

    #[test]
    fn generated_textures_use_straight_alpha_and_validate_size() {
        let mut state = Drawing::default();
        assert!(state.generate(&[0; 4], -1, 1).is_err());
        assert!(state.generate(&[0; 4], 2, 2).is_err());
        state
            .generate(&[64, 0, 128, 128, 0, 0, 0, 0], 2, 1)
            .unwrap();
        assert_eq!(state.uploads[0].bytes, [128, 0, 255, 128, 0, 0, 0, 0]);
    }
}
