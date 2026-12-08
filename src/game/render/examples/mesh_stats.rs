//! Prints statistics for the terrain mesh built from a `.vxl` map.
//!
//!     cargo run --release -p osp-render --example mesh_stats -- Resources/Maps/Title.vxl

use std::path::PathBuf;

use osp_client::GameMap;
use osp_render::terrain::build_terrain_mesh;

fn main() {
    let path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("Resources/Maps/Title.vxl"));
    let data = std::fs::read(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let map = GameMap::load_from_bytes(&data, None)
        .unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
    let start = std::time::Instant::now();
    let mesh = build_terrain_mesh(&map);
    println!(
        "{}: {} vertices, {} indices, {} triangles, built in {:.1} ms",
        path.display(),
        mesh.vertices.len(),
        mesh.indices.len(),
        mesh.indices.len() / 3,
        start.elapsed().as_secs_f64() * 1000.0
    );
    println!(
        "vertex buffer: {:.1} MiB, index buffer: {:.1} MiB",
        (mesh.vertices.len() * std::mem::size_of::<osp_render::terrain::TerrainVertex>()) as f64
            / (1024.0 * 1024.0),
        (mesh.indices.len() * 4) as f64 / (1024.0 * 1024.0)
    );
}
