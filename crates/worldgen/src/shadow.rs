//! Small scenes shared by free play and deterministic lighting captures.
use super::ShadowVariant;
use zc_voxel::{BlockId as B, CHUNK_AREA, CHUNK_SIZE_X, CHUNK_SIZE_Z, Chunk};

const GROUND: usize = 63;

pub fn generate(chunk: &mut Chunk, variant: ShadowVariant) {
    let (x0, z0) = chunk.pos.origin();
    chunk.blocks[..CHUNK_AREA].fill(B::BEDROCK);
    chunk.blocks[CHUNK_AREA..GROUND * CHUNK_AREA].fill(B::STONE);
    for z in 0..CHUNK_SIZE_Z {
        for x in 0..CHUNK_SIZE_X {
            let wx = x0.saturating_add(x as i32);
            let wz = z0.saturating_add(z as i32);
            for h in 0..=13 {
                let block = scene_cell(wx, h, wz, variant);
                chunk.set_block(x, GROUND + h, z, block);
                if block != B::AIR && block != B::WATER {
                    chunk.heightmap[x + z * CHUNK_SIZE_X] = (GROUND + h) as i16;
                }
            }
        }
    }
}

fn scene_cell(x: i32, h: usize, z: i32, variant: ShadowVariant) -> B {
    let tunnel = (-22..=14).contains(&z);
    match variant {
        ShadowVariant::DugCave => {
            let inside = tunnel && x.abs_diff(0) <= 7;
            if h == 0 {
                return if inside { B::STONE } else { B::GRASS };
            }
            if inside && h <= 11 {
                return match h {
                    1..=6 if x.abs_diff(0) <= 4 => B::AIR,
                    11 => B::GRASS,
                    _ => B::DIRT,
                };
            }
        }
        ShadowVariant::Bend => {
            if h <= 2 && (20..=30).contains(&x) && z.abs_diff(0) <= 6 {
                return if h == 0 { B::SAND } else { B::WATER };
            }
            let inside = tunnel && x.abs_diff(0) <= 8;
            if h == 0 {
                return if inside { B::STONE } else { B::GRASS };
            }
            if inside && h <= 11 && (h == 11 || x.abs_diff(0) == 8 || z == -22) {
                return B::STONE;
            }
            if h <= 8 && z.abs_diff(0) <= 8 {
                for (left, right, material) in
                    [(-32, -18, B::STONE), (-54, -38, B::WHITE_TERRACOTTA)]
                {
                    if (left..=right).contains(&x)
                        && (x == left || x == right || z.abs_diff(0) == 8 || h == 8)
                    {
                        return material;
                    }
                }
            }
            if (x, h, z) == (-46, 3, 0) {
                return B::GLOWSTONE;
            }
            if h <= 7
                && (8..=24).contains(&x)
                && (28..=36).contains(&z)
                && (z == 28 || z == 36 || h == 7)
            {
                return B::COBBLESTONE;
            }
            let occluder = h < 11 && (-7..=3).contains(&x) && (-5..=-3).contains(&z);
            let inner = h <= 9
                && (((-4..=-3).contains(&x) && (-6..=-5).contains(&z))
                    || ((3..=4).contains(&x) && (2..=3).contains(&z)));
            let arch =
                (18..=19).contains(&z) && x.abs_diff(0) <= 6 && (h == 13 || x.abs_diff(0) >= 5);
            if occluder || inner || arch {
                return B::STONE;
            }
        }
    }
    let (dx, dz) = (x.abs_diff(12), z.abs_diff(20));
    if dx == 0 && dz == 0 && h <= 7 {
        return B::WOOD;
    }
    let radius = if h == 10 { 1 } else { 3 };
    if (6..=10).contains(&h) && dx <= radius && dz <= radius && !(dx == 3 && dz == 3) {
        return B::LEAVES;
    }
    B::AIR
}

#[cfg(test)]
mod tests {
    use super::*;
    use zc_voxel::{BlockPos, ChunkPos};
    #[test]
    fn seam_pool_tree_and_emitter() {
        let variant = ShadowVariant::Bend;
        for (pos, expected) in [
            (BlockPos::new(15, 70, 32), B::COBBLESTONE),
            (BlockPos::new(16, 70, 32), B::COBBLESTONE),
            (BlockPos::new(-46, 66, 0), B::GLOWSTONE),
            (BlockPos::new(24, 65, -1), B::WATER),
            (BlockPos::new(12, 72, 20), B::LEAVES),
        ] {
            let mut chunk = Chunk::new(pos.chunk());
            generate(&mut chunk, variant);
            assert_eq!(chunk.blocks[pos.local().unwrap().index()], expected);
        }
        let mut chunk = Chunk::new(ChunkPos::default());
        generate(&mut chunk, ShadowVariant::DugCave);
        assert_eq!(chunk.block(0, 69, 1), B::AIR);
        assert_eq!(chunk.block(0, 70, 1), B::DIRT);
        assert_eq!(chunk.block(0, 74, 1), B::GRASS);
    }
}
