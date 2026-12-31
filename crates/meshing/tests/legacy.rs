//! Each row was recorded with the original Zig 0.16 CPU mesher (6346dc24).
//! Fields are block ID followed by count and CRC32 of each packed pass.
use zc_meshing::{Mesh, Neighbors, Vertex};
use zc_voxel::{BlockId, Chunk, ChunkPos, PackedLight};

#[test]
#[cfg(target_endian = "little")]
fn zig_packed_geometry_matches_all_block_shapes() {
    let mut chunk = Chunk::new(ChunkPos::new(0, 0));
    for x in 0..16 {
        for y in 0..16 {
            for z in 0..16 {
                chunk.light[Chunk::index(x, y, z)] =
                    PackedLight::new(((x + y + z) % 16) as u8, x as u8, y as u8, z as u8);
            }
        }
    }
    let mut failed = Vec::new();
    for row in include_str!("blocks.txt").lines() {
        let fields: Vec<_> = row.split_ascii_whitespace().collect();
        let id = BlockId(fields[0].parse().unwrap());
        chunk.set_block(3, 5, 7, id);
        let mut mesh = Mesh::build(&chunk, Neighbors::default(), &[[7; 3]; 256]);
        // Zig left the fluid material bit unused. Check its new value
        // separately, then compare all original geometry and lighting bytes.
        for vertex in &mut mesh.fluid {
            assert_eq!(
                vertex.blocklight & Vertex::LAVA_FLAG != 0,
                id == BlockId::LAVA
            );
            vertex.blocklight &= !Vertex::LAVA_FLAG;
        }
        for (n, vertices) in [mesh.solid, mesh.cutout, mesh.fluid].iter().enumerate() {
            let count: usize = fields[1 + n * 2].parse().unwrap();
            let crc = u32::from_str_radix(fields[2 + n * 2], 16).unwrap();
            let bytes = bytemuck::cast_slice(vertices);
            let actual = crc32fast::hash(bytes);
            if vertices.len() != count || actual != crc {
                failed.push(format!(
                    "{} {}: {}:{} != {}:{}",
                    id.0,
                    id.def().name,
                    vertices.len(),
                    actual,
                    count,
                    crc
                ));
            }
        }
    }
    assert!(failed.is_empty(), "{} mismatches: {failed:?}", failed.len());
}
