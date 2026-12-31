//! Indirect streams are immutable per layer/cascade. A single frame-local
//! instance buffer uses original draw indices even when batches are reordered.
use super::*;
use crate::resources::Slice;

struct Group {
    page: usize,
    offset: u64,
    count: u32,
}

#[derive(Default)]
pub(super) struct Batch {
    cascade: Option<usize>,
    groups: Vec<Group>,
    commands: Buf,
    boxes: Option<Buf>,
    vertices: u64,
}

impl Batch {
    pub fn matches(&self, program: Program, layer: Layer, index: Option<usize>) -> bool {
        self.cascade == index
            && layer == Layer::Opaque
            && matches!(
                program,
                Program::Shadow | Program::Terrain | Program::Wireframe | Program::Geometry
            )
    }
}

/// CPU scratch reused across frames. Each stream is copied into its own
/// fence-owned GPU buffer before the next stream can reuse these page lists.
#[derive(Default)]
pub(crate) struct Streams {
    pages: Vec<Vec<[u32; 4]>>,
    boxes: Vec<Vec<[[f32; 4]; 2]>>,
    batches: [Batch; 5],
}

impl Streams {
    fn add(&mut self, idx: usize, slice: Slice, bounds: Option<[[f32; 4]; 2]>) {
        let page = slice.page;
        if page >= self.pages.len() {
            self.pages.resize_with(page + 1, Vec::new);
        }
        self.pages[page].push([slice.count, 1, slice.first, idx as u32]);
        if let Some(bounds) = bounds {
            if page >= self.boxes.len() {
                self.boxes.resize_with(page + 1, Vec::new);
            }
            self.boxes[page].push(bounds);
        }
    }

    pub(super) fn prepare(
        &mut self,
        slot: &mut Slot,
        c: &Commands<'_>,
        slices: &[Slice],
    ) -> Result<&[Batch]> {
        let settings = c.frame.settings;
        if !slot.gpu.caps.indirect || !(settings.indirect || settings.shadow_indirect) {
            return Ok(&[]);
        }
        let mut active = 0;
        for cascade in [None, Some(0), Some(1), Some(2), Some(3)] {
            let cull = cascade.is_none() && c.passes.contains(&Pass::Culling);
            self.pages.iter_mut().for_each(Vec::clear);
            self.boxes.iter_mut().for_each(Vec::clear);
            if let Some(i) = cascade {
                if !settings.shadow_indirect || c.casters[i].is_empty() {
                    continue;
                }
                for &idx in c.casters[i] {
                    self.add(idx, slices[idx], None);
                }
            } else if settings.indirect {
                if cull {
                    for &(idx, bounds) in c.candidates {
                        self.add(idx, slices[idx], Some(bounds));
                    }
                } else {
                    for &idx in c.visible {
                        let draw = &c.frame.draws[idx];
                        if draw.layer == Layer::Opaque && draw.tint == Vec3::ONE {
                            self.add(idx, slices[idx], None);
                        }
                    }
                }
            }
            let batch = &mut self.batches[active];
            batch.groups.clear();
            batch.vertices = 0;
            let mut offset = 0;
            for (page, items) in self.pages.iter().enumerate() {
                for chunk in items.chunks(slot.gpu.limits.max_draw_indirect_count as usize) {
                    batch.groups.push(Group {
                        page,
                        offset,
                        count: chunk.len() as u32,
                    });
                    offset += std::mem::size_of_val(chunk) as u64;
                    batch.vertices += chunk.iter().map(|item| u64::from(item[0])).sum::<u64>();
                }
            }
            if batch.groups.is_empty() {
                continue;
            }
            batch.cascade = cascade;
            batch.commands = slot.upload_segments(&self.pages)?;
            batch.boxes = if cull {
                Some(slot.upload_segments(&self.boxes)?)
            } else {
                None
            };
            active += 1;
        }
        Ok(&self.batches[..active])
    }
}

impl Recording<'_> {
    pub(super) fn cull(&self) -> Result<()> {
        let Some(batch) = self.batches.iter().find(|b| b.boxes.is_some()) else {
            return Ok(());
        };
        let p = self.bind(
            Program::Cull,
            &[
                Binding::Buffer(batch.boxes.unwrap()),
                Binding::Buffer(batch.commands),
            ],
        )?;
        let m = Mat4::from_cols_array_2d(&self.commands.scene.view_proj);
        let (x, y, z, w) = (m.row(0), m.row(1), m.row(2), m.row(3));
        let mut push = [0f32; 25];
        for (i, plane) in [w + x, w - x, w + y, w - y, z, w - z]
            .into_iter()
            .enumerate()
        {
            push[i * 4..i * 4 + 4].copy_from_slice(&plane.to_array());
        }
        let count = (batch.commands.range / 16) as u32;
        let groups = count.div_ceil(64);
        if groups > self.gpu.limits.max_compute_work_group_count[0] {
            return Err(RenderError::Invalid(
                "culling dispatch exceeds device limit",
            ));
        }
        push[24] = f32::from_bits(count);
        p.push(self.cmd, &push);
        let barrier = vk::MemoryBarrier2::default()
            .src_stage_mask(vk::PipelineStageFlags2::COMPUTE_SHADER)
            .src_access_mask(vk::AccessFlags2::SHADER_STORAGE_WRITE)
            .dst_stage_mask(vk::PipelineStageFlags2::DRAW_INDIRECT)
            .dst_access_mask(vk::AccessFlags2::INDIRECT_COMMAND_READ);
        // SAFETY: Commands and bounds have equal counts. The shader changes
        // instanceCount to zero for rejected draws without moving offsets.
        unsafe {
            self.gpu.raw.cmd_dispatch(self.cmd, groups, 1, 1);
            self.gpu.memory_barrier(self.cmd, barrier);
        }
        Ok(())
    }

    pub(super) fn indirect(
        &self,
        batch: &Batch,
        pipeline: &Pipeline,
        dry_samples: bool,
    ) -> (u32, u64) {
        let mut push = [0f32; 21];
        push[20] = f32::from(dry_samples);
        if let Some(i) = batch.cascade {
            push[..16].copy_from_slice(bytemuck::cast_slice(&self.commands.shadows.matrices[i]));
            push[16..20].copy_from_slice(&[0., -1., i as f32, self.commands.shadows.texel_size[i]]);
        } else {
            push[..16].copy_from_slice(&Mat4::IDENTITY.to_cols_array());
            push[19] = -1.;
        }
        pipeline.push(self.cmd, &push);
        for group in &batch.groups {
            // SAFETY: Every emitted draw references this page. Commands have
            // 16-byte stride, valid firstInstance, and respect maxDrawIndirectCount.
            unsafe {
                self.gpu.raw.cmd_bind_vertex_buffers(
                    self.cmd,
                    0,
                    &[self.resources.meshes.page(group.page)],
                    &[0],
                );
                self.gpu.raw.cmd_draw_indirect(
                    self.cmd,
                    batch.commands.buffer,
                    group.offset,
                    group.count,
                    16,
                );
            }
        }
        (batch.groups.len() as u32, batch.vertices)
    }
}
