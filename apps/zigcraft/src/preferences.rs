//! Change the window and its GPU resources between submitted frames.
use crate::Host;
use anyhow::{Context, Result};
use zc_assets::Assets;
use zc_client::{Materials, Settings};

impl Host {
    fn set_mode(&mut self, (w, h, fullscreen): (u32, u32, bool)) -> Result<()> {
        self.platform.change_mode(w, h, fullscreen)?;
        if self.platform.window.is_none() {
            self.renderer.resize(w, h)?;
        }
        Ok(())
    }

    /// CPU lookup tables and the active settings snapshot are committed by
    /// the session only after all window and renderer operations succeed.
    pub(super) fn change_video(
        &mut self,
        next: &Settings,
        assets: &Assets,
    ) -> Result<Option<Materials>> {
        let window = |s: &Settings| (s.window_width, s.window_height, s.fullscreen);
        let old_mode = window(&self.settings);
        let mode_changed = window(next) != old_mode;
        let vsync_changed = next.vsync != self.settings.vsync;
        let result = (|| -> Result<_> {
            if mode_changed {
                self.set_mode(window(next)).context("change window mode")?;
            }
            if vsync_changed {
                self.renderer.set_vsync(next.vsync)?;
            }
            // The backend stages an entire material set before replacing any
            // bindings. Leave this as the final fallible operation.
            if next.texture_pack != self.settings.texture_pack
                || next.max_texture_resolution != self.settings.max_texture_resolution
            {
                return Ok(Some(Materials::upload(&mut self.renderer, assets, next)?));
            }
            if next.environment_map != self.settings.environment_map {
                Materials::set_environment(&mut self.renderer, assets, &next.environment_map)?;
            }
            Ok(None)
        })();
        result.map_err(|mut error| {
            if vsync_changed && let Err(failure) = self.renderer.set_vsync(self.settings.vsync) {
                error = error.context(format!("failed to restore vsync ({failure})"));
            }
            if mode_changed && let Err(failure) = self.set_mode(old_mode) {
                error = error.context(format!("failed to restore window ({failure:#})"));
            }
            error
        })
    }
}
