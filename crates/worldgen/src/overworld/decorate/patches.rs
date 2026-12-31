//! Revision 5. Thin potential roots in world space before sampling expensive
//! surfaces. Neither a failed placement nor a chunk boundary advances a stream.
use super::{
    B, Biome, Chunk, Controls, HEIGHT, Overworld, Random, SIDE, Sample, Site, Tree,
    biome_definition,
};
use crate::overworld::{noise::smoothstep, schematics::canopy};

const CARDINAL: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

fn stream(seed: u64, x: i32, z: i32) -> Random {
    let point = (u64::from(x as u32) << 32) | u64::from(z as u32);
    Random::new(seed ^ point)
}

fn near_spawn(x: i32, z: i32, radius: u32) -> bool {
    x.abs_diff(8).max(z.abs_diff(8)) <= radius
}

/// A local maximum in a radius-three disk owns the site. Coordinate ties
/// break identically on both sides. There is no recursive dependency on
/// whether the competing points themselves survived.
fn wins(seed: u64, x: i32, z: i32, rank: u64) -> bool {
    for dz in -3..=3 {
        for dx in -3..=3 {
            if dx * dx + dz * dz > 9 || (dx == 0 && dz == 0) {
                continue;
            }
            let (Some(nx), Some(nz)) = (x.checked_add(dx), z.checked_add(dz)) else {
                continue;
            };
            if (stream(seed, nx, nz).next(), nx, nz) > (rank, x, z) {
                return false;
            }
        }
    }
    true
}

struct Patch<'a> {
    world: &'a Overworld,
    columns: &'a [Sample],
    origin: (i32, i32),
}

impl Overworld {
    pub(super) fn patches(&self, chunk: &mut Chunk, columns: &[Sample]) {
        let patch = Patch {
            world: self,
            columns,
            origin: chunk.pos.origin(),
        };
        // Replay all roots whose canopy can touch this chunk, in global
        // (z, x) order so overlapping leaves have a consistent owner.
        let range = -canopy::REACH..SIDE as i32 + canopy::REACH;
        for z in range.clone() {
            for x in range.clone() {
                patch.tree(chunk, x, z);
            }
        }
        patch.understory(chunk);
    }
}

impl Patch<'_> {
    fn sample(&self, x: i32, z: i32) -> Sample {
        if (x as usize) < SIDE && (z as usize) < SIDE {
            self.columns[x as usize + z as usize * SIDE]
        } else {
            let (ox, oz) = self.origin;
            self.world
                .margin_sample(ox.saturating_add(x), oz.saturating_add(z))
        }
    }

    fn neighbors(&self, x: i32, z: i32) -> [i32; 4] {
        CARDINAL.map(|(dx, dz)| self.sample(x + dx, z + dz).height)
    }

    fn tree(&self, chunk: &mut Chunk, x: i32, z: i32) {
        let (ox, oz) = self.origin;
        let (Some(wx), Some(wz)) = (ox.checked_add(x), oz.checked_add(z)) else {
            return;
        };
        let mut rng = stream(self.world.seed, wx, wz);
        if near_spawn(wx, wz, 6) || !wins(self.world.seed, wx, wz, rng.next()) {
            return;
        }
        let grove = self
            .world
            .fields
            .variant
            .sample(wx as f32, wz as f32, 31., 2);
        if grove < -0.16 {
            return;
        }
        let s = self.sample(x, z);
        let y = s.height + 1;
        if s.height < self.world.sea() || y + canopy::HEIGHT > HEIGHT as i32 {
            return;
        }
        let slope = relief(s.height, self.neighbors(x, z));
        if slope > 1 {
            return;
        }
        let (biome, ground) = if (x as usize) < SIDE && (z as usize) < SIDE {
            (
                chunk.biome(x as usize, z as usize),
                chunk.block(x as usize, s.height as usize, z as usize),
            )
        } else {
            self.world.remote_surface(wx, wz, s)
        };
        let control = Controls::blended(self.world.region_seed(), wx, wz);
        let density =
            smoothstep(-0.16, 0.13, grove) * (0.55 + 0.55 * control.vegetation + 0.35 * s.humidity);
        for &kind in biome_definition(biome).trees {
            let spec = kind.spec();
            if !spec.ground.contains(&ground) || (matches!(kind, Tree::Mangrove) && slope != 0) {
                continue;
            }
            // The candidate disk already limits dense stands. Reserve
            // room in mixed woods for the next species in the palette.
            let weight = match kind {
                Tree::Oak => 0.44,
                Tree::Birch => 0.47,
                Tree::SparseOak => 0.08,
                _ => (spec.chance * 11.).min(1.),
            };
            if rng.unit() < weight * density {
                canopy::plant(chunk, [x, y, z], kind, spec.shape, &mut rng);
                break;
            }
        }
    }

    fn understory(&self, chunk: &mut Chunk) {
        let (ox, oz) = self.origin;
        let sea = self.world.sea();
        for (i, s) in self.columns.iter().enumerate() {
            let (x, z) = (i % SIDE, i / SIDE);
            let (wx, wz) = (ox.saturating_add(x as i32), oz.saturating_add(z as i32));
            let h = s.height as usize;
            if !(1..HEIGHT - 1).contains(&h) || near_spawn(wx, wz, 2) {
                continue;
            }
            let depth = (sea - s.height).max(0) as u8;
            let target = chunk.block(x, h + 1, z);
            if target != B::AIR && target != B::WATER {
                continue;
            }
            let biome = chunk.biome(x, z);
            let mut rng = stream(self.world.region_seed(), wx, wz);
            let mut site = Site {
                root: [x, h + 1, z],
                ground: chunk.block(x, h, z),
                depth,
                vegetation: Controls::blended(self.world.region_seed(), wx, wz).vegetation,
                variant: None,
                palette_rocks: false, // Only the relief-aware pass below places rocks.
            };
            if depth > 0 {
                // Keep the surface water layer unbroken, even over river beds.
                if depth > 1 {
                    site.ground_cover(chunk, biome, &mut rng);
                }
                continue;
            }
            let (x, z) = (x as i32, z as i32);
            let adjacent = self.neighbors(x, z);
            let slope = relief(s.height, adjacent);
            let bank = s.height <= sea + 2
                && (adjacent.iter().any(|&h| h < sea)
                    || CARDINAL
                        .iter()
                        .any(|&(dx, dz)| self.sample(x + dx * 2, z + dz * 2).height < sea));
            let patch = self.world.fields.detail.sample(wx as f32, wz as f32, 8., 2);
            let scatter = self.world.fields.alt.sample(wx as f32, wz as f32, 5., 2);
            let moist = s.humidity > 0.55 || bank;
            let exposed = matches!(site.ground, B::STONE | B::GRAVEL);
            let mountain = matches!(
                biome,
                Biome::Mountains | Biome::StonyPeaks | Biome::JaggedPeaks
            );
            let rock = (slope > 1 && matches!(site.ground, B::GRASS | B::DIRT))
                || (exposed && (slope > 1 || mountain || bank || biome == Biome::StonyShore));
            let grassland = matches!(
                biome,
                Biome::Plains
                    | Biome::DryPlains
                    | Biome::CoastalPlains
                    | Biome::Meadow
                    | Biome::Foothills
            );
            let (flower_edge, flower_chance) = if grassland {
                (-0.38, 0.24)
            } else {
                (-0.28, 0.42)
            };
            let cover = if rock && scatter > 0.34 && rng.unit() < 0.72 {
                Some(if scatter < 0.44 {
                    B::STONE_SLAB
                } else if moist {
                    B::MOSSY_COBBLESTONE
                } else {
                    B::COBBLESTONE
                })
            } else if slope > 1 {
                continue;
            } else if bank
                && matches!(site.ground, B::GRASS | B::SAND | B::DIRT | B::MUD)
                && rng.unit() < smoothstep(-0.22, 0.32, patch) * 0.85
            {
                Some(B::TALL_GRASS)
            } else if site.ground == B::GRASS && patch < flower_edge && rng.unit() < flower_chance {
                Some(if scatter < 0. {
                    B::FLOWER_YELLOW
                } else {
                    B::FLOWER_RED
                })
            } else {
                None
            };
            if let Some(block) = cover {
                chunk.set_block(x as usize, h + 1, z as usize, block);
            } else {
                // Gate both shared and biome-specific grasses with the same patch.
                let tufts = if grassland {
                    0.7 * smoothstep(0.08, 0.40, patch)
                } else {
                    0.05 + smoothstep(-0.15, 0.32, patch)
                };
                site.vegetation *= tufts * if moist { 1. } else { 0.7 };
                site.ground_cover(chunk, biome, &mut rng);
            }
        }
    }
}

fn relief(h: i32, neighbors: [i32; 4]) -> i32 {
    neighbors.map(|n| (h - n).abs()).into_iter().max().unwrap()
}

#[test]
fn every_crown_has_a_face_connected_path_to_the_trunk() {
    use Tree::*;
    for kind in [
        Oak,
        Birch,
        Spruce,
        Jungle,
        Acacia,
        SwampOak,
        Mangrove,
        HugeRedMushroom,
        HugeBrownMushroom,
    ] {
        for seed in 0..32 {
            let mut chunk = Chunk::new(zc_voxel::ChunkPos::new(0, 0));
            canopy::plant(
                &mut chunk,
                [8, 65, 8],
                kind,
                kind.spec().shape,
                &mut Random::new(seed),
            );
            // Flood the isolated tree from its base, leaving only detached voxels.
            assert_ne!(chunk.block(8, 65, 8), B::AIR);
            let mut pending = vec![(8, 65, 8)];
            while let Some((x, y, z)) = pending.pop() {
                if chunk.block(x, y, z) == B::AIR {
                    continue;
                }
                chunk.set_block(x, y, z, B::AIR);
                pending.extend([
                    (x - 1, y, z),
                    (x + 1, y, z),
                    (x, y - 1, z),
                    (x, y + 1, z),
                    (x, y, z - 1),
                    (x, y, z + 1),
                ]);
            }
            assert!(
                chunk.blocks.iter().all(|&b| b == B::AIR),
                "{kind:?}, seed {seed}"
            );
        }
    }
}
