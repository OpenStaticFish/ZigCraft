//! Recording backend for frame extraction and render graph tests.
use crate::*;
use std::collections::HashSet;

#[derive(Default)]
pub struct Recorder {
    pub caps: Capabilities,
    pub size: [u32; 2],
    pub frames: u64,
    pub passes: Vec<Pass>,
    pub visible: Vec<usize>,
    pub casters: [Vec<usize>; 4],
    pub scene: Globals,
    pub history_reset: bool,
    pub skip_next: bool,
    /// Optional deterministic allocation limit for upload and recovery tests.
    pub mesh_limit: Option<usize>,
    pub meshes: HashSet<MeshId>,
    pub idle_waits: usize,
    pub texture_batches: Vec<Vec<TextureId>>,
}

impl Backend for Recorder {
    fn capabilities(&self) -> &Capabilities {
        &self.caps
    }
    fn extent(&self) -> [u32; 2] {
        self.size
    }
    fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        self.size = [w, h];
        Ok(())
    }
    fn set_vsync(&mut self, _: bool) -> Result<()> {
        Ok(())
    }
    fn update_textures(&mut self, changes: &[TextureUpdate<'_>]) -> Result<()> {
        self.texture_batches
            .push(changes.iter().map(TextureUpdate::id).collect());
        Ok(())
    }
    fn remove_texture(&mut self, _: TextureId) {}
    fn upload_mesh(&mut self, id: MeshId, _: &[Vertex]) -> Result<()> {
        if self
            .mesh_limit
            .is_some_and(|limit| self.meshes.len() >= limit)
        {
            return Err(RenderError::OutOfMemory);
        }
        self.meshes.insert(id);
        Ok(())
    }
    fn remove_mesh(&mut self, id: MeshId) {
        self.meshes.remove(&id);
    }
    fn wait_idle(&mut self) -> Result<()> {
        self.idle_waits += 1;
        Ok(())
    }
    fn submit(&mut self, c: &Commands<'_>) -> Result<FrameOutput> {
        graph::validate(c.passes)?;
        if std::mem::take(&mut self.skip_next) {
            return Ok(FrameOutput::default());
        }
        self.frames += 1;
        self.passes.clear();
        self.passes.extend_from_slice(c.passes);
        self.visible.clear();
        self.visible.extend_from_slice(c.visible);
        for (out, indices) in self.casters.iter_mut().zip(c.casters) {
            out.clear();
            out.extend_from_slice(indices);
        }
        self.scene = c.scene;
        self.history_reset = c.reset_history;
        Ok(FrameOutput {
            frame: self.frames,
            rendered: true,
            ..Default::default()
        })
    }
}
