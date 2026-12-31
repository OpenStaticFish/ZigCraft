//! Revision 5 variants share the original trunk and crown cores. The
//! optional skirts, spires and asymmetric lobes all fit the replay margin.
use super::{B, Voxel};
use crate::overworld::{biome::Tree, random::Random};
use zc_voxel::{CHUNK_SIZE_X as SIDE, Chunk};

pub(in crate::overworld) const REACH: i32 = 2;
pub(in crate::overworld) const HEIGHT: i32 = 13;

pub(in crate::overworld) fn plant(
    chunk: &mut Chunk,
    [x, y, z]: [i32; 3],
    kind: Tree,
    shape: &[Voxel],
    rng: &mut Random,
) {
    use Tree::*;
    let lift = rng.below(4) as i32;
    let turn = rng.below(4);
    let trunk = if matches!(kind, Mangrove) {
        B::MANGROVE_LOG
    } else {
        shape[0].1
    };
    let mut put = |dx: i32, dy: i32, dz: i32, block: B| {
        let (dx, dz) = match turn {
            0 => (dx, dz),
            1 => (-dz, dx),
            2 => (-dx, -dz),
            _ => (dz, -dx),
        };
        debug_assert!(dx.abs().max(dz.abs()) <= REACH && dy < HEIGHT);
        let (col, row, h) = ((x + dx) as usize, (z + dz) as usize, (y + dy) as usize);
        if col >= SIDE || row >= SIDE {
            return;
        }
        // Bent trunks can reach an earlier crown even when both roots
        // satisfy spacing. Only displace crown voxels, never terrain or water.
        let previous = chunk.block(col, h, row);
        let structural = block == trunk || block == B::MANGROVE_ROOTS;
        if previous == B::AIR || structural && is_crown(previous) {
            chunk.set_block(col, h, row, block);
        }
    };
    for dy in 0..lift {
        put(0, dy, 0, trunk);
    }
    if matches!(kind, Mangrove) {
        put(0, lift, 0, trunk);
    }
    if matches!(kind, Acacia) {
        put(0, lift + 3, 0, trunk);
    }
    if matches!(kind, HugeRedMushroom) {
        // Connect the four lower rim blocks to the cap above them.
        for (dx, dz) in [(2, 0), (-2, 0), (0, 2), (0, -2)] {
            put(dx, lift + 3, dz, B::RED_MUSHROOM_BLOCK);
        }
    }
    for &Voxel([dx, dy, dz], block, chance) in shape {
        if chance < 1. && rng.unit() >= chance {
            continue;
        }
        let mut dx = i32::from(dx);
        if matches!(kind, Acacia) {
            // Shorten the bend by one and keep the umbrella inside the halo.
            if dx == 4 {
                continue;
            }
            dx = (dx - 1).max(0);
        }
        let dy = if block == B::MANGROVE_ROOTS {
            i32::from(dy)
        } else {
            i32::from(dy) + lift
        };
        put(dx, dy, i32::from(dz), block);
    }

    let (leaf, shoulder) = match kind {
        Oak | SparseOak | DenseOak | SwampOak => (B::LEAVES, 3),
        Birch | DenseBirch => (B::BIRCH_LEAVES, 4),
        Spruce | DenseSpruce => (B::SPRUCE_LEAVES, 2),
        Jungle => (B::JUNGLE_LEAVES, 7),
        Mangrove => (B::MANGROVE_LEAVES, 4),
        _ => return,
    };
    let h = lift + shoulder;
    if matches!(kind, Spruce | DenseSpruce) {
        if lift > 0 {
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                put(dx, h + 1, dz, leaf);
                put(dx, h + 4, dz, leaf);
            }
            put(0, h + 5, 0, leaf);
        }
        return;
    }

    // A narrow, higher tip for birches and younger standards; older crowns
    // spread out laterally, with a longer bough on the rotated positive X side.
    if matches!(kind, Birch | DenseBirch) || lift == 0 {
        put(0, h + 2, 0, leaf);
        if lift < 2 {
            return;
        }
    }
    for (dx, dz) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
        if dx == 1 || rng.unit() < 0.75 {
            put(2 * dx, h, 2 * dz, leaf);
            if lift >= 2 {
                put(2 * dx, h - 1, 2 * dz, leaf);
            }
        }
        put(dx + dz, h - 1, dz - dx, leaf);
        if rng.unit() < 0.65 {
            // The mangrove's top layer has only a central leaf. Other
            // broadleaf cores already have this cardinal connection.
            if matches!(kind, Mangrove) {
                put(dx, h + 1, dz, leaf);
            }
            put(dx + dz, h + 1, dz - dx, leaf);
        }
    }
}

fn is_crown(block: B) -> bool {
    matches!(
        block,
        B::LEAVES
            | B::BIRCH_LEAVES
            | B::SPRUCE_LEAVES
            | B::JUNGLE_LEAVES
            | B::ACACIA_LEAVES
            | B::MANGROVE_LEAVES
            | B::VINE
            | B::BROWN_MUSHROOM_BLOCK
            | B::RED_MUSHROOM_BLOCK
    )
}

#[test]
fn opposing_acacia_bends_take_priority_over_leaves_even_across_a_seam() {
    use super::ACACIA_TREE;
    // Seeds 29 and 12 produce equal lifts and opposite (+X and -X) bends.
    // The second layout replays the first root from the chunk to the west.
    for x in [5, -2] {
        let mut chunk = Chunk::new(zc_voxel::ChunkPos::new(0, 0));
        let overlap = (x + 2) as usize;
        plant(
            &mut chunk,
            [x, 65, 5],
            Tree::Acacia,
            ACACIA_TREE,
            &mut Random::new(29),
        );
        assert_eq!(chunk.block(overlap, 69, 6), B::ACACIA_LEAVES);
        plant(
            &mut chunk,
            [x + 3, 65, 6],
            Tree::Acacia,
            ACACIA_TREE,
            &mut Random::new(12),
        );
        for h in 68..=69 {
            assert_eq!(chunk.block(overlap, h, 6), B::ACACIA_LOG);
        }
    }
}
