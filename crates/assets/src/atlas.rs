use super::{Assets, is_component, load, names};
use anyhow::{Result, ensure};
use image::{Rgba, RgbaImage};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use zc_voxel::{BlockId, MAX_BLOCK_TYPES};

pub const TILES_PER_ROW: u32 = 16;
pub const TILE_SIZES: [u32; 6] = [16, 32, 64, 128, 256, 512];

/// Diffuse is sRGB. The material maps are linear. The green channel of
/// roughness holds displacement, as specified by the terrain shader.
pub struct MaterialMaps {
    pub normal: RgbaImage,
    pub roughness: RgbaImage,
}
pub struct Atlas {
    pub diffuse: RgbaImage,
    pub material: Option<MaterialMaps>,
    pub tile_size: u32,
    pub tiles: [[u16; 3]; MAX_BLOCK_TYPES],
    pub averages: [[u8; 3]; MAX_BLOCK_TYPES],
    pub luminance: [f32; MAX_BLOCK_TYPES],
    pub loaded: usize,
    pub fallback: usize,
}

struct Tile {
    diffuse: Vec<PathBuf>,
    leaf_fallback: Option<&'static str>,
    normal: Option<PathBuf>,
    roughness: Option<PathBuf>,
    height: Option<PathBuf>,
    color: [f32; 3],
}

fn diffuse_paths<'a>(path: &'a Path, name: &'a str) -> impl Iterator<Item = PathBuf> + 'a {
    const SEARCH: [&str; 5] = [
        "",
        "block",
        "item",
        "assets/minecraft/textures/block",
        "assets/minecraft/textures/item",
    ];
    let plain = format!("{name}.png");
    let aliases = names::aliases(name);
    ["_diff", ""]
        .into_iter()
        .map(move |suffix| path.join(name).join(format!("{name}{suffix}.png")))
        .chain(
            aliases
                .iter()
                .flat_map(move |file| SEARCH.into_iter().map(move |sub| path.join(sub).join(file))),
        )
        .chain((!aliases.contains(&plain.as_str())).then(|| path.join(plain)))
        .filter(|p| p.is_file())
}

impl Tile {
    fn find(pack: &Path, name: &'static str, color: [f32; 3], leaves: bool) -> Self {
        let channel = |keys: &[&str]| {
            keys.iter()
                .map(|suffix| pack.join(name).join(format!("{name}{suffix}.png")))
                .find(|p| p.is_file())
        };
        Self {
            // A corrupt preferred leaf must not hide a usable pack alias.
            diffuse: diffuse_paths(pack, name)
                .take(if leaves { usize::MAX } else { 1 })
                .collect(),
            leaf_fallback: leaves.then_some(name),
            normal: channel(&["_nor_gl", "_normal"]),
            roughness: channel(&["_rough", "_roughness"]),
            height: channel(&["_disp", "_height"]),
            color,
        }
    }
    fn has_material(&self) -> bool {
        self.normal.is_some() || self.roughness.is_some() || self.height.is_some()
    }
}

fn pixels(path: Option<&Path>) -> Option<RgbaImage> {
    let path = path?;
    match load(path) {
        Ok(image) => Some(image.into_rgba8()),
        Err(error) => {
            tracing::warn!(%error,"failed texture, substituting default");
            None
        }
    }
}

impl Assets {
    /// Tile allocation is independent of the pack contents and follows block
    /// id then top, bottom and side. Tile 0 is the reserved white texel.
    pub fn atlas(&self, pack: &str, max_size: u32) -> Result<Atlas> {
        ensure!(is_component(pack), "invalid pack name");
        let textures = self.path().join("textures");
        let mut path = textures.join(pack);
        if !path.is_dir() {
            path = textures.join("default");
        }
        let mut mappings = [[0u16; 3]; MAX_BLOCK_TYPES];
        let mut indices = HashMap::new();
        let mut tiles = Vec::new();
        for block in BlockId::ALL.into_iter().filter(|b| *b != BlockId::AIR) {
            let def = block.def();
            for (index, name) in [def.texture_top, def.texture_bottom, def.texture_side]
                .into_iter()
                .enumerate()
            {
                mappings[block.0 as usize][index] = *indices.entry(name).or_insert_with(|| {
                    tiles.push(Tile::find(
                        &path,
                        name,
                        def.default_color,
                        block.is_leaves(),
                    ));
                    tiles.len() as u16
                });
            }
        }
        ensure!(
            tiles.len() < MAX_BLOCK_TYPES,
            "more texture tiles required than an atlas can hold"
        );
        let size = tiles
            .iter()
            .flat_map(|t| &t.diffuse)
            .find_map(|p| image::image_dimensions(p).ok())
            .map(|(w, h)| w.max(h))
            .unwrap_or(16);
        let limit = TILE_SIZES
            .into_iter()
            .rfind(|v| *v <= max_size)
            .unwrap_or(16);
        let tile_size = TILE_SIZES
            .into_iter()
            .find(|&v| v >= size)
            .unwrap_or(512)
            .min(limit);
        let side = tile_size * TILES_PER_ROW;
        let mut diffuse = RgbaImage::from_pixel(side, side, Rgba([255; 4]));
        let mut material = tiles.iter().any(Tile::has_material).then(|| MaterialMaps {
            normal: RgbaImage::from_pixel(side, side, Rgba([128, 128, 255, 0])),
            roughness: RgbaImage::from_pixel(side, side, Rgba([255, 0, 0, 255])),
        });
        let mut loaded = 0;
        let mut averages = [[255; 3]; MAX_BLOCK_TYPES];
        let mut luminance = [1.0; MAX_BLOCK_TYPES];
        for (i, tile) in tiles.iter().enumerate() {
            let index = i + 1;
            let x0 = index as u32 % TILES_PER_ROW * tile_size;
            let y0 = index as u32 / TILES_PER_ROW * tile_size;
            let image = tile.diffuse.iter().find_map(|p| pixels(Some(p)));
            if image.is_some() {
                loaded += 1;
            }
            // Flat replacement color would seal the entire canopy.
            let image = image.or_else(|| {
                let name = tile.leaf_fallback?;
                let default = textures.join("default");
                if path == default {
                    return None;
                }
                diffuse_paths(&default, name).find_map(|p| pixels(Some(&p)))
            });
            let normal = pixels(tile.normal.as_deref());
            let roughness = pixels(tile.roughness.as_deref());
            let height = pixels(tile.height.as_deref());
            let [r, g, b] = tile.color.map(|v| (v * 255.) as u8);
            let mut sum = [0.0f64; 3];
            let mut weight = 0.;
            for y in 0..tile_size {
                for x in 0..tile_size {
                    let sample = |img: &RgbaImage| {
                        img.get_pixel(x * img.width() / tile_size, y * img.height() / tile_size)
                            .0
                    };
                    let rgba = image.as_ref().map(sample).unwrap_or([r, g, b, 255]);
                    diffuse.put_pixel(x0 + x, y0 + y, Rgba(rgba));
                    let w = rgba[3] as f64;
                    for (total, channel) in sum.iter_mut().zip(rgba) {
                        *total += channel as f64 * w;
                    }
                    weight += w;
                    if let Some(material) = &mut material {
                        if let Some(img) = &normal {
                            let [r, g, b, _] = sample(img);
                            material
                                .normal
                                .put_pixel(x0 + x, y0 + y, Rgba([r, g, b, 255]));
                        }
                        let rough = roughness.as_ref().map_or(255, |img| sample(img)[0]);
                        let disp = height.as_ref().map_or(0, |img| sample(img)[0]);
                        material
                            .roughness
                            .put_pixel(x0 + x, y0 + y, Rgba([rough, disp, 0, 255]));
                    }
                }
            }
            if weight > 0. {
                let avg = sum.map(|v| (v / weight).round() as u8);
                let [r, g, b] = avg.map(|v| v as f32 / 255.);
                luminance[index] = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.18, 1.);
                averages[index] = avg;
            }
        }
        Ok(Atlas {
            diffuse,
            material,
            tile_size,
            tiles: mappings,
            averages,
            luminance,
            loaded,
            fallback: tiles.len() - loaded,
        })
    }
}
impl Atlas {
    pub fn uv(tile: u16) -> [f32; 4] {
        let unit = 1. / TILES_PER_ROW as f32;
        [
            f32::from(tile % 16) * unit,
            f32::from(tile / 16) * unit,
            unit,
            unit,
        ]
    }
    pub fn top_color(&self, block: BlockId) -> [u8; 3] {
        self.averages[self.tiles[block.0 as usize][0] as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_packs_keep_leaf_cutouts_and_respect_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("textures");
        for pack in ["default", "partial"] {
            std::fs::create_dir_all(root.join(pack)).unwrap();
        }
        let mut leaves = RgbaImage::from_pixel(2, 2, Rgba([137, 134, 131, 255]));
        leaves.put_pixel(0, 0, Rgba([0; 4]));
        leaves.save(root.join("default/spruce_leaves.png")).unwrap();
        let assets = Assets::new(dir.path());
        let atlas = assets.atlas("partial", 16).unwrap();
        let tile = u32::from(atlas.tiles[BlockId::SPRUCE_LEAVES.0 as usize][0]);
        let (x, y) = (tile % 16 * 16, tile / 16 * 16);
        assert_eq!(atlas.diffuse.get_pixel(x, y)[3], 0);
        assert_eq!(atlas.top_color(BlockId::SPRUCE_LEAVES), [137, 134, 131]);
        assert_eq!(atlas.loaded, 0);
        std::fs::write(root.join("partial/spruce_leaves.png"), b"invalid PNG").unwrap();
        let corrupt = assets.atlas("partial", 16).unwrap();
        assert_eq!(corrupt.diffuse.get_pixel(x, y)[3], 0);
        assert_eq!(corrupt.top_color(BlockId::SPRUCE_LEAVES), [137, 134, 131]);
        assert_eq!(corrupt.loaded, 0);
        leaves.put_pixel(0, 0, Rgba([12, 34, 56, 255]));
        leaves.save(root.join("partial/leaves_spruce.png")).unwrap();
        let custom = assets.atlas("partial", 16).unwrap();
        assert_eq!(custom.diffuse.get_pixel(x, y).0, [12, 34, 56, 255]);
        assert_eq!(custom.loaded, 1);
    }
    #[test]
    fn stable_tiles_with_missing_and_pbr_textures() {
        let dir = tempfile::tempdir().unwrap();
        let assets = Assets::new(dir.path());
        let before = assets.atlas("default", 512).unwrap();
        assert_eq!(before.loaded, 0);
        assert!(before.material.is_none());
        let stone = dir.path().join("textures/rock/stone");
        std::fs::create_dir_all(&stone).unwrap();
        for (channel, red) in [("diff", 19), ("nor_gl", 115), ("rough", 80), ("disp", 33)] {
            RgbaImage::from_pixel(64, 64, Rgba([red, 51, 98, 255]))
                .save(stone.join(format!("stone_{channel}.png")))
                .unwrap();
        }
        let after = assets.atlas("rock", 32).unwrap();
        assert_eq!(after.tiles, before.tiles);
        assert_eq!(after.tile_size, 32);
        assert_eq!(after.tiles[1], [1; 3]);
        assert_eq!(after.tiles[3][1], after.tiles[2][0]);
        assert_eq!(after.top_color(BlockId::STONE), [19, 51, 98]);
        let material = after.material.unwrap();
        assert_eq!(material.roughness.get_pixel(32, 0).0, [80, 33, 0, 255]);
        assert_eq!(material.normal.get_pixel(32, 0).0, [115, 51, 98, 255]);
    }
    #[test]
    fn refuses_nested_or_absolute_pack_and_environment_names() {
        let assets = Assets::new(".");
        for name in [".", "..", "/home", "a/b", "a\\b", ""] {
            assert!(assets.atlas(name, 16).is_err());
            assert!(assets.environment(name).is_err());
        }
    }
    #[test]
    fn original_layouts_and_aliases() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("textures/small/block");
        std::fs::create_dir_all(&folder).unwrap();
        RgbaImage::from_pixel(1, 1, Rgba([9, 20, 25, 255]))
            .save(folder.join("grass_block_top.png"))
            .unwrap();
        let assets = Assets::new(dir.path());
        assert_eq!(assets.packs().unwrap(), ["small"]);
        let atlas = assets.atlas("small", 512).unwrap();
        assert_eq!(atlas.top_color(BlockId::GRASS), [9, 20, 25]);
    }
}
