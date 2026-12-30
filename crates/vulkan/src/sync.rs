//! Synchronization shared by the two recording paths. Keep the precise
//! synchronization2 scopes at call sites. On a 1.0 device, widen only the
//! split shader and vertex-input scopes and preserve subresource ranges.
use super::{Device, vk};
use vk::{
    AccessFlags as Access, AccessFlags2 as Access2, PipelineStageFlags as Stage,
    PipelineStageFlags2 as Stage2,
};

fn stage(mut flags: Stage2, empty: Stage) -> Stage {
    if flags.is_empty() {
        return empty;
    }
    if flags.intersects(Stage2::VERTEX_ATTRIBUTE_INPUT | Stage2::INDEX_INPUT) {
        flags &= !(Stage2::VERTEX_ATTRIBUTE_INPUT | Stage2::INDEX_INPUT);
        flags |= Stage2::VERTEX_INPUT;
    }
    // The low bits of the synchronization2 masks have their core values.
    // Fail loudly if a future call site adds an unmapped high bit.
    Stage::from_raw(u32::try_from(flags.as_raw()).expect("unmapped pipeline stage"))
}

fn access(mut flags: Access2) -> Access {
    let reads = Access2::SHADER_STORAGE_READ | Access2::SHADER_SAMPLED_READ;
    if flags.intersects(reads) {
        flags &= !reads;
        flags |= Access2::SHADER_READ;
    }
    if flags.contains(Access2::SHADER_STORAGE_WRITE) {
        flags &= !Access2::SHADER_STORAGE_WRITE;
        flags |= Access2::SHADER_WRITE;
    }
    Access::from_raw(u32::try_from(flags.as_raw()).expect("unmapped memory access"))
}

impl Device {
    /// # Safety
    /// The command buffer is recording outside a render pass on the graphics
    /// queue. The producer and consumer scopes must cover the resource uses.
    pub(super) unsafe fn memory_barrier(
        &self,
        cmd: vk::CommandBuffer,
        barrier: vk::MemoryBarrier2<'_>,
    ) {
        // SAFETY: The caller provides a live command buffer and matching
        // scopes. Only stack-local descriptions are borrowed during the call.
        unsafe {
            if self.legacy.is_some() {
                let memory = vk::MemoryBarrier::default()
                    .src_access_mask(access(barrier.src_access_mask))
                    .dst_access_mask(access(barrier.dst_access_mask));
                self.raw.cmd_pipeline_barrier(
                    cmd,
                    stage(barrier.src_stage_mask, Stage::TOP_OF_PIPE),
                    stage(barrier.dst_stage_mask, Stage::BOTTOM_OF_PIPE),
                    vk::DependencyFlags::empty(),
                    &[memory],
                    &[],
                    &[],
                );
            } else {
                self.raw.cmd_pipeline_barrier2(
                    cmd,
                    &vk::DependencyInfo::default().memory_barriers(&[barrier]),
                );
            }
        }
    }

    /// # Safety
    /// The caller tracks the image's layouts and owns each referenced
    /// subresource for the duration of recording and execution.
    pub(super) unsafe fn image_barrier(
        &self,
        cmd: vk::CommandBuffer,
        barrier: vk::ImageMemoryBarrier2<'_>,
    ) {
        // SAFETY: The exact image, ownership, layouts and subresource range
        // survive the conversion. An empty source/destination scope maps to
        // top/bottom of pipe, respectively, with an empty access mask.
        unsafe {
            if self.legacy.is_some() {
                let image = vk::ImageMemoryBarrier::default()
                    .src_access_mask(access(barrier.src_access_mask))
                    .dst_access_mask(access(barrier.dst_access_mask))
                    .old_layout(barrier.old_layout)
                    .new_layout(barrier.new_layout)
                    .src_queue_family_index(barrier.src_queue_family_index)
                    .dst_queue_family_index(barrier.dst_queue_family_index)
                    .image(barrier.image)
                    .subresource_range(barrier.subresource_range);
                self.raw.cmd_pipeline_barrier(
                    cmd,
                    stage(barrier.src_stage_mask, Stage::TOP_OF_PIPE),
                    stage(barrier.dst_stage_mask, Stage::BOTTOM_OF_PIPE),
                    vk::DependencyFlags::empty(),
                    &[],
                    &[],
                    &[image],
                );
            } else {
                self.raw.cmd_pipeline_barrier2(
                    cmd,
                    &vk::DependencyInfo::default().image_memory_barriers(&[barrier]),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_preserve_high_bits_and_empty_stage_direction() {
        assert_eq!(stage(Stage2::NONE, Stage::TOP_OF_PIPE), Stage::TOP_OF_PIPE);
        assert_eq!(
            stage(Stage2::NONE, Stage::BOTTOM_OF_PIPE),
            Stage::BOTTOM_OF_PIPE
        );
        assert_eq!(
            stage(
                Stage2::VERTEX_ATTRIBUTE_INPUT | Stage2::DRAW_INDIRECT,
                Stage::TOP_OF_PIPE
            ),
            Stage::VERTEX_INPUT | Stage::DRAW_INDIRECT
        );
        assert_eq!(
            access(
                Access2::SHADER_SAMPLED_READ
                    | Access2::SHADER_STORAGE_WRITE
                    | Access2::TRANSFER_WRITE
            ),
            Access::SHADER_READ | Access::SHADER_WRITE | Access::TRANSFER_WRITE
        );
        assert_eq!(access(Access2::NONE), Access::empty());
    }
}
