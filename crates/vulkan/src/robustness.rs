//! Legal, bounded robustness2 probe. Robust buffer access applies to shader
//! access outside a descriptor range, not out-of-bounds transfer commands.
use super::*;

impl Vulkan {
    pub fn robustness_test(&mut self) -> Result<()> {
        self.checked(Self::probe_robustness)
    }

    fn probe_robustness(&mut self) -> Result<()> {
        if !self.supports_robustness2() {
            return Err(RenderError::Unsupported(
                "VK_EXT_robustness2 robustBufferAccess2",
            ));
        }
        self.drain()?;
        let mut slot = Slot::new(&self.gpu)?;
        let marker = 0x1234_5678_u32;
        let mut source = Buffer::new(&self.gpu, 4096, vk::BufferUsageFlags::STORAGE_BUFFER, true)?;
        let mut target = Buffer::new(&self.gpu, 16, vk::BufferUsageFlags::STORAGE_BUFFER, true)?;
        source.write(0, bytemuck::cast_slice(&[marker; 1024]))?;
        target.write(0, &[255; 16])?;
        let samples = vk::SampleCountFlags::TYPE_1;
        self.pipelines
            .ensure(&self.gpu, Program::Robustness, samples)?;
        let pipeline = self.pipelines.get(Program::Robustness, samples);
        slot.begin()?;
        let set = slot.set(
            pipeline,
            &[
                Binding::Buffer(source.descriptor().range(16)),
                Binding::Buffer(target.descriptor()),
            ],
        )?;
        pipeline.bind(slot.cmd, set);
        // Beyond descriptor range but still inside the real allocation.
        pipeline.push(slot.cmd, &512u32);
        // SAFETY: robustBufferAccess2 is enabled. The shader has one invocation
        // and writes exactly two u32s into a disjoint 16-byte destination.
        unsafe {
            self.gpu.raw.cmd_dispatch(slot.cmd, 1, 1, 1);
        }
        slot.finish_probe()?;
        let result = target.read(8)?;
        if result != bytemuck::cast_slice::<_, u8>(&[marker, 0]) {
            return Err(RenderError::Device(
                "robustBufferAccess2 probe returned unexpected data".into(),
            ));
        }
        Ok(())
    }
}
