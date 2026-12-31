use crate::Settings;
use anyhow::Result;
use zc_assets::{Assets, Atlas};
use zc_meshing::Tiles;
use zc_renderer::{Backend, Renderer, TextureId, TextureUpdate};
use zc_voxel::{BlockId, Face};

/// Retain only material lookups after staging the atlas. A 512-pixel PBR pack
/// can otherwise hold another 768 MiB of pixels for the lifetime of the game.
pub struct Materials {
    pub tiles: Tiles,
    pub pbr: bool,
    pub colors: [[u8; 3]; 256],
    pub resolution: u32,
}

impl Materials {
    pub fn upload<B: Backend>(
        renderer: &mut Renderer<B>,
        assets: &Assets,
        settings: &Settings,
    ) -> Result<Self> {
        let limit = renderer.capabilities().max_texture_size.max(256) / 16;
        let atlas = assets.atlas(
            &settings.texture_pack,
            settings.max_texture_resolution.min(limit),
        )?;
        let (w, h) = atlas.diffuse.dimensions();
        tracing::info!(
            w,
            h,
            loaded = atlas.loaded,
            fallback = atlas.fallback,
            pack = settings.texture_pack,
            "texture atlas"
        );
        let mut changes = vec![TextureUpdate::Rgba(
            TextureId::ATLAS,
            [w, h],
            &atlas.diffuse,
        )];
        if let Some(maps) = &atlas.material {
            changes.push(TextureUpdate::Rgba(TextureId::NORMAL, [w, h], &maps.normal));
            changes.push(TextureUpdate::Rgba(
                TextureId::ROUGHNESS,
                [w, h],
                &maps.roughness,
            ));
        } else {
            changes.push(TextureUpdate::Remove(TextureId::NORMAL));
            changes.push(TextureUpdate::Remove(TextureId::ROUGHNESS));
        }
        let hdri;
        if settings.environment_map == "default" || settings.environment_map.is_empty() {
            changes.push(TextureUpdate::Remove(TextureId::ENVIRONMENT));
        } else {
            hdri = assets.environment(&settings.environment_map)?;
            changes.push(TextureUpdate::Environment(
                [hdri.width, hdri.height],
                &hdri.pixels,
            ));
        }
        renderer.update_textures(&changes)?;
        let mut colors = [[0; 3]; 256];
        for block in BlockId::ALL {
            colors[block.0 as usize] = atlas.top_color(block);
        }
        Ok(Self {
            tiles: atlas.tiles,
            pbr: atlas.material.is_some(),
            resolution: atlas.tile_size,
            colors,
        })
    }

    pub fn set_environment<B: Backend>(
        renderer: &mut Renderer<B>,
        assets: &Assets,
        name: &str,
    ) -> Result<()> {
        if name == "default" || name.is_empty() {
            renderer.remove_texture(TextureId::ENVIRONMENT);
        } else {
            let hdri = assets.environment(name)?;
            renderer.set_environment(hdri.width, hdri.height, &hdri.pixels)?;
        }
        Ok(())
    }

    pub fn uv(&self, block: BlockId) -> [f32; 4] {
        self.face_uv(block, Face::Top)
    }

    pub(crate) fn face_uv(&self, block: BlockId, face: Face) -> [f32; 4] {
        // Keep texture filtering inside the selected tile in UI quads.
        let [u, v, w, h] = Atlas::uv(self.tiles[block.0 as usize][(face as usize).min(2)]);
        let inset = 0.5 / (self.resolution as f32 * 16.);
        [u + inset, v + inset, w - 2. * inset, h - 2. * inset]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zc_renderer::recording::Recorder;

    #[test]
    fn failed_environment_decode_leaves_the_whole_material_set_intact() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let assets = Assets::new(dir.path());
        let mut renderer = Renderer::new(Recorder::default());
        let mut settings = Settings::default();
        Materials::upload(&mut renderer, &assets, &settings)?;
        assert_eq!(
            renderer.backend().texture_batches,
            [vec![
                TextureId::ATLAS,
                TextureId::NORMAL,
                TextureId::ROUGHNESS,
                TextureId::ENVIRONMENT,
            ]]
        );
        settings.environment_map = "missing-file.exr".into();
        assert!(Materials::upload(&mut renderer, &assets, &settings).is_err());
        assert_eq!(renderer.backend().texture_batches.len(), 1);
        Ok(())
    }
}
