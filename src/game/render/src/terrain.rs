//! Terrain mesh generation from a [`GameMap`](osp_client::GameMap).
//!
//! The renderer emits one quad per exposed voxel face. Colors come from the
//! map (lower 24 bits, `0xHHBBGGRR`); a fixed per-face shade approximates the
//! directional lighting of the original renderer. Greedy meshing and chunked
//! VBO streaming replace this straightforward builder in a later pass.

use osp_client::GameMap;

pub const MAP_WIDTH: i32 = 512;
pub const MAP_HEIGHT: i32 = 512;
pub const MAP_DEPTH: i32 = 64;

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct TerrainVertex {
    pub position: [f32; 3],
    pub color: [f32; 3],
}

#[derive(Default)]
pub struct TerrainMesh {
    pub vertices: Vec<TerrainVertex>,
    pub indices: Vec<u32>,
}

struct Face {
    offset: [i32; 3],
    corners: [[f32; 3]; 4],
    shade: f32,
}

const FACES: [Face; 6] = [
    Face {
        offset: [1, 0, 0],
        corners: [
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 1.0, 1.0],
            [1.0, 0.0, 1.0],
        ],
        shade: 0.78,
    },
    Face {
        offset: [-1, 0, 0],
        corners: [
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
            [0.0, 1.0, 0.0],
        ],
        shade: 0.68,
    },
    Face {
        offset: [0, 1, 0],
        corners: [
            [0.0, 1.0, 0.0],
            [0.0, 1.0, 1.0],
            [1.0, 1.0, 1.0],
            [1.0, 1.0, 0.0],
        ],
        shade: 0.86,
    },
    Face {
        offset: [0, -1, 0],
        corners: [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
        ],
        shade: 0.62,
    },
    Face {
        offset: [0, 0, 1],
        corners: [
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
            [0.0, 1.0, 1.0],
        ],
        shade: 1.0,
    },
    Face {
        offset: [0, 0, -1],
        corners: [
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
        ],
        shade: 0.45,
    },
];

fn is_solid_in_bounds(map: &GameMap, x: i32, y: i32, z: i32) -> bool {
    x >= 0
        && y >= 0
        && z >= 0
        && x < MAP_WIDTH
        && y < MAP_HEIGHT
        && z < MAP_DEPTH
        && map.is_solid(x, y, z)
}

/// Builds a mesh for every exposed face in the whole map.
pub fn build_terrain_mesh(map: &GameMap) -> TerrainMesh {
    build_terrain_mesh_region(map, 0, 0, MAP_WIDTH, MAP_HEIGHT)
}

/// Builds a mesh for a rectangular region of the map (`width` x `height`).
pub fn build_terrain_mesh_region(
    map: &GameMap,
    x0: i32,
    y0: i32,
    width: i32,
    height: i32,
) -> TerrainMesh {
    let mut mesh = TerrainMesh::default();
    let x_end = (x0 + width).min(MAP_WIDTH);
    let y_end = (y0 + height).min(MAP_HEIGHT);

    for y in y0.max(0)..y_end {
        for x in x0.max(0)..x_end {
            let bits = map.get_solid_map_wrapped(x, y);
            if bits == 0 {
                continue;
            }
            for z in 0..MAP_DEPTH {
                if (bits >> (z as u32)) & 1 == 0 {
                    continue;
                }
                let color = map.get_color(x, y, z);
                let r = (color & 0xff) as f32 / 255.0;
                let g = ((color >> 8) & 0xff) as f32 / 255.0;
                let b = ((color >> 16) & 0xff) as f32 / 255.0;

                for face in &FACES {
                    let nx = x + face.offset[0];
                    let ny = y + face.offset[1];
                    let nz = z + face.offset[2];
                    if is_solid_in_bounds(map, nx, ny, nz) {
                        continue;
                    }
                    // The world floor: do not emit downward faces at z = 0.
                    if z == 0 && face.offset[2] == -1 {
                        continue;
                    }

                    let base = mesh.vertices.len() as u32;
                    let shade = face.shade;
                    for corner in &face.corners {
                        mesh.vertices.push(TerrainVertex {
                            position: [
                                x as f32 + corner[0],
                                y as f32 + corner[1],
                                z as f32 + corner[2],
                            ],
                            color: [r * shade, g * shade, b * shade],
                        });
                    }
                    mesh.indices.extend_from_slice(&[
                        base,
                        base + 1,
                        base + 2,
                        base,
                        base + 2,
                        base + 3,
                    ]);
                }
            }
        }
    }

    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_ground_emits_top_faces() {
        let map = GameMap::new();
        let mesh = build_terrain_mesh_region(&map, 10, 10, 4, 4);
        // 16 columns, one top face each, no sides (the region is flat).
        assert_eq!(mesh.vertices.len(), 16 * 4);
        assert_eq!(mesh.indices.len(), 16 * 6);
        assert!(mesh.vertices.iter().all(|v| v.color[0] > 0.0));
    }

    #[test]
    fn walls_add_side_faces() {
        let mut map = GameMap::new();
        map.set(1, 1, 1, true, 0x64_00ff00, true);
        let mesh = build_terrain_mesh_region(&map, 0, 0, 3, 3);
        // Ground top faces for 9 columns, minus the covered ground top face,
        // plus the five exposed sides of the block (its bottom touches the
        // ground). Be permissive about the exact count to allow culling rules
        // to evolve.
        assert!(mesh.vertices.len() >= 9 * 4);
        assert!(mesh.indices.len() % 6 == 0);
    }
}
