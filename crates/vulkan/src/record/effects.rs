//! Screen-space and light-volume effects.
use super::*;
use Binding::Buffer as B;
use Sampler::{Linear, Nearest};
use zc_render_api::Matrix;

#[repr(C, align(16))]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct SsaoParams {
    projection: Matrix,
    inverse: Matrix,
    samples: [[f32; 4]; 64],
    radius: f32,
    bias: f32,
    padding: [f32; 2],
}

const _: () = {
    assert!(size_of::<SsaoParams>() == 1168);
    assert!(std::mem::offset_of!(SsaoParams, inverse) == 64);
    assert!(std::mem::offset_of!(SsaoParams, samples) == 128);
    assert!(std::mem::offset_of!(SsaoParams, radius) == 1152);
    assert!(std::mem::offset_of!(SsaoParams, bias) == 1156);
};

impl Recording<'_> {
    pub(super) fn compose(&mut self) -> Result<()> {
        let t = self.resources.targets;
        let s = self.commands.frame.settings;
        let [w, h] = t.key.size;
        let push = [
            f32::from(s.bloom),
            s.bloom_intensity,
            s.vignette,
            s.film_grain,
            f32::from(s.color_grading > 0.),
            s.color_grading,
            w as f32,
            h as f32,
        ];
        let target = if t.key.fxaa {
            &t.fixed.pre_fxaa
        } else {
            &t.fixed.output
        };
        self.fullscreen(
            Program::Compose,
            target,
            &[
                self.sampled(t.scene(), Linear),
                B(self.uniforms.scene),
                self.sampled(t.bloom(), Linear),
                self.tex(TextureId::COLOR_LUT, Linear),
            ],
            &push,
        )
    }

    pub(super) fn fxaa(&mut self) -> Result<()> {
        let t = self.resources.targets;
        let [w, h] = t.key.output;
        self.fullscreen(
            Program::Fxaa,
            &t.fixed.output,
            &[self.sampled(&t.fixed.pre_fxaa, Linear)],
            &[1. / w as f32, 1. / h as f32, 8., 0.125],
        )
    }

    pub(super) fn taa(&mut self) -> Result<()> {
        let t = self.resources.targets;
        let s = self.commands.frame.settings;
        let [w, h] = t.key.size;
        let write = t.history_write();
        let reset = self.commands.reset_history || t.history.is_none();
        let push = [
            f32::from_bits(w),
            f32::from_bits(h),
            s.taa_blend_factor.clamp(0., 1.),
            s.taa_velocity_rejection.max(0.00001),
            f32::from(reset),
        ];
        self.fullscreen(
            Program::Taa,
            &t.taa[write],
            &[
                self.sampled(&t.hdr, Linear),
                self.sampled(&t.taa[1 - write], Linear),
                self.sampled(&t.velocity, Nearest),
            ],
            &push,
        )
    }

    pub(super) fn bloom(&mut self) -> Result<()> {
        let t = self.resources.targets;
        let s = self.commands.frame.settings;
        let mut src = t.scene();
        for (i, image) in t.down.iter().enumerate() {
            let [w, h] = src.size();
            let push = [
                w as f32,
                h as f32,
                f32::from(i == 0),
                0.5,
                f32::from_bits(i as u32),
            ];
            self.fullscreen(Program::Down, image, &[self.sampled(src, Linear)], &push)?;
            src = image;
        }
        for (i, image) in t.up.iter().enumerate().rev() {
            let [w, h] = src.size();
            self.fullscreen(
                Program::Up,
                image,
                &[self.sampled(src, Linear), self.sampled(&t.down[i], Linear)],
                &[w as f32, h as f32, 1., s.bloom_intensity],
            )?;
            src = image;
        }
        Ok(())
    }

    pub(super) fn ssao(&mut self) -> Result<()> {
        let t = self.resources.targets;
        let s = self.commands.frame.settings;
        let mut proj = Mat4::from_cols_array_2d(&self.commands.projection);
        proj.y_axis.y *= -1.;
        let rotation = if s.projection_mode == ProjectionMode::Standard {
            // terrain.vert flips all of clip Y, including the jitter term.
            proj.z_axis.y *= -1.;
            world_to_view(&self.commands.sky)
        } else {
            Mat4::IDENTITY
        };
        let mut data = SsaoParams {
            projection: proj.to_cols_array_2d(),
            inverse: proj.inverse().to_cols_array_2d(),
            samples: [[0.; 4]; 64],
            radius: s.ssao_radius,
            bias: s.ssao_bias,
            padding: [0.; 2],
        };
        let samples = s.ssao_samples.clamp(1, 64) as u8;
        // Keep the full 64-entry ABI, distributing the chosen subset across
        // the hemisphere so the radius stays independent of sample count.
        for i in 0..samples as usize {
            let u = i as f32 / f32::from(samples);
            let (y, x) = (2.3999631 * i as f32).sin_cos();
            let sample = Vec3::new(x, y, u + 0.1).normalize() * (0.1 + u * u * 0.9);
            data.samples[i] = sample.extend(0.).to_array();
        }
        let params = self.slot.upload(bytemuck::bytes_of(&data))?;
        self.fullscreen(
            Program::Ssao(samples),
            &t.ao,
            &[
                self.sampled(&t.geometry_depth, Nearest),
                self.sampled(&t.normals, Nearest),
                self.sampled(self.resources.textures.noise(), Sampler::Noise),
                B(params),
            ],
            &rotation.to_cols_array(),
        )?;
        self.fullscreen(Program::Blur, &t.blur, &[self.sampled(&t.ao, Linear)], &[])
    }

    pub(super) fn lpv(&mut self) -> Result<()> {
        let t = self.resources.targets;
        let frame = self.commands.frame;
        let grid = t.key.grid;
        let groups = grid.div_ceil(4);
        let count = frame.lights.len().min(2048);
        let cells = grid.pow(3) as usize;
        if !frame.lpv_occlusion.is_empty() && frame.lpv_occlusion.len() != cells {
            return Err(RenderError::Invalid("occlusion grid size"));
        }
        let next = targets::LpvHistory {
            origin: self.commands.scene.lpv_origin,
            voxel_light_revision: frame.voxel_light_revision,
            cell: self.commands.scene.lpv_params[2],
            iterations: frame.settings.lpv_iterations.min(32),
            interval: frame.settings.lpv_update_interval_frames.clamp(1, 120),
            count,
            age: 0,
        };
        let previous = t.fixed.lpv_history.get();
        if !frame.reset_history
            && let Some(old) = previous
            && old.age + 1 < next.interval
            && old
                == (targets::LpvHistory {
                    age: old.age,
                    ..next
                })
        {
            t.fixed.lpv_history.set(Some(targets::LpvHistory {
                age: old.age + 1,
                ..next
            }));
            self.lpv = (count != 0 && next.iterations % 2 == 1) as usize;
            return Ok(());
        }
        t.fixed.lpv_history.set(Some(next));
        // An empty grid needs no compute. Black fallback images were cleared
        // by target initialization. Clear again only on the lit-to-empty edge.
        if count == 0 {
            if previous.is_some_and(|old| old.count != 0) {
                for image in &t.fixed.radiance[0] {
                    image.clear(self.cmd, [0.; 4]);
                }
                self.stats.lpv_updated = true;
            }
            return Ok(());
        }
        self.stats.lpv_updated = true;
        let lights = self
            .slot
            .upload_iter(frame.lights[..count].iter().map(|light| {
                [
                    light.position.extend(light.radius).to_array(),
                    (light.color * light.intensity).extend(1.).to_array(),
                ]
            }))?;
        let occupancy = if frame.lpv_occlusion.is_empty() {
            self.slot.upload_zeroed((cells * 4) as u64)?
        } else {
            self.slot
                .upload(bytemuck::cast_slice(&frame.lpv_occlusion))?
        };
        let volume = |image: &Image| {
            image.transition(self.cmd, Layout::GENERAL);
            Binding::Image(
                vk::DescriptorImageInfo::default()
                    .image_view(image.view)
                    .image_layout(Layout::GENERAL),
            )
        };
        let [r, g, b] = t.fixed.radiance[0].each_ref().map(volume);
        let p = self.bind(Program::LpvInject, &[r, g, b, B(lights)])?;
        let origin = self.commands.scene.lpv_origin;
        p.push(
            self.cmd,
            &[
                origin[0],
                origin[1],
                origin[2],
                self.commands.scene.lpv_params[2],
                grid as f32,
                0.,
                0.,
                0.,
                f32::from_bits(count as u32),
            ],
        );
        // SAFETY: Shader guards workgroup tails and reads only uploaded lights.
        unsafe {
            self.gpu.raw.cmd_dispatch(self.cmd, groups, groups, groups);
        }
        for _ in 0..next.iterations {
            let next = 1 - self.lpv;
            let [r, g, b] = t.fixed.radiance[self.lpv].each_ref().map(volume);
            let [dr, dg, db] = t.fixed.radiance[next].each_ref().map(volume);
            let p = self.bind(Program::LpvPropagate, &[r, g, b, dr, dg, db, B(occupancy)])?;
            p.push(
                self.cmd,
                &[f32::from_bits(grid), 0., 0., 0., 0.14, 0.82, 0., 0.],
            );
            // SAFETY: Distinct input/output volumes, with GENERAL-to-GENERAL
            // storage barriers between dispatches, and matching occupancy length.
            unsafe {
                self.gpu.raw.cmd_dispatch(self.cmd, groups, groups, groups);
            }
            self.lpv = next;
        }
        for image in &t.fixed.radiance[self.lpv] {
            image.sampled(self.cmd);
        }
        Ok(())
    }
}
