//! Port of `Sources/Core/VoxelModelLoader.*`.
//!
//! Loads a KV6 model plus the optional `BASENAME.meta.json` sidecar
//! (`Origin`, `ForceMaterial`). The metadata parser keeps the original error
//! messages.

use osp_core::error::{CoreError, CoreResult};
use osp_core::fs;
use osp_core::math::Vector3;
use osp_core::voxel::{MaterialType, VoxelModel};

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

#[derive(Debug, Default)]
struct Metadata {
    origin: Option<Vector3>,
    force_material: Option<MaterialType>,
}

impl Metadata {
    fn parse(root: &serde_json::Value) -> CoreResult<Self> {
        let mut meta = Metadata::default();
        let Some(object) = root.as_object() else {
            return Ok(meta);
        };

        if let Some(origin) = object.get("Origin") {
            meta.origin = Some(read_vector3(origin, "Origin")?);
        }

        if let Some(material) = object.get("ForceMaterial") {
            let Some(name) = material.as_str() else {
                return Err(raise("ForceMaterial must be a string"));
            };
            meta.force_material = Some(match name {
                "Default" => MaterialType::Default,
                "Emissive" => MaterialType::Emissive,
                other => {
                    return Err(raise(format!(
                        "ForceMaterial: Unrecognized value '{other}'"
                    )));
                }
            });
        }

        Ok(meta)
    }
}

fn read_vector3(json: &serde_json::Value, name: &str) -> CoreResult<Vector3> {
    let invalid = || {
        raise(format!(
            "{name} must be vector consisting of three real values"
        ))
    };
    let array = json.as_array().ok_or_else(invalid)?;
    if array.len() != 3 {
        return Err(invalid());
    }
    let mut values = [0.0f32; 3];
    for (i, value) in array.iter().enumerate() {
        // jsoncpp's `isConvertibleTo(realValue)` accepts numbers and numeric
        // strings; the metadata files in the wild use numbers.
        let number = value.as_f64().ok_or_else(invalid)?;
        values[i] = number as f32;
    }
    Ok(Vector3::make(values[0], values[1], values[2]))
}

/// Loads a KV6 voxel model with its optional metadata sidecar.
pub fn load_voxel_model(path: &str) -> CoreResult<VoxelModel> {
    let metadata_path = {
        let mut p = path.to_owned();
        if let Some(i) = p.rfind('.') {
            p.truncate(i);
        }
        p.push_str(".meta.json");
        p
    };

    let mut meta = Metadata::default();
    if fs::file_exists(&metadata_path) {
        let bytes = fs::read_all_bytes(&metadata_path)?;
        let text = String::from_utf8_lossy(&bytes);
        let root: serde_json::Value = serde_json::from_str(&text)
            .map_err(|_| raise("The voxel model metadata file is not a valid JSON file."))?;
        meta = Metadata::parse(&root)?;
    }

    let data = fs::read_all_bytes(path)?;
    let mut reader = &data[..];
    let mut model = VoxelModel::load_kv6(&mut reader)?;

    if let Some(origin) = meta.origin {
        model.set_origin(origin);
    }
    if let Some(material) = meta.force_material {
        model.force_material(material);
    }

    Ok(model)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn kv6_bytes() -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(b"Kvxl");
        data.extend_from_slice(&2u32.to_le_bytes());
        data.extend_from_slice(&1u32.to_le_bytes());
        data.extend_from_slice(&2u32.to_le_bytes());
        data.extend_from_slice(&0f32.to_le_bytes());
        data.extend_from_slice(&0f32.to_le_bytes());
        data.extend_from_slice(&0f32.to_le_bytes());
        data.extend_from_slice(&2u32.to_le_bytes());
        data.extend_from_slice(&0x0000ffu32.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.push(0);
        data.push(0);
        data.extend_from_slice(&0xff0000u32.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes());
        data.push(0);
        data.push(0);
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes());
        data
    }

    #[test]
    fn loads_metadata_origin_and_material() {
        fs::close();
        let dir = std::env::temp_dir().join(format!(
            "osp-voxmeta-{}-{}",
            std::process::id(),
            osp_core::math::sample_random()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("model.kv6"), kv6_bytes()).unwrap();
        std::fs::write(
            dir.join("model.meta.json"),
            br#"{"Origin":[1.5,-2.0,3.0],"ForceMaterial":"Emissive"}"#,
        )
        .unwrap();
        fs::add_file_system(Arc::new(fs::DirectoryFileSystem::new(&dir, false)));

        let model = load_voxel_model("model.kv6").unwrap();
        assert_eq!(model.origin(), Vector3::make(1.5, -2.0, 3.0));
        assert_eq!(model.color(0, 0, 0).unwrap() >> 24, 1);

        fs::close();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_unknown_material() {
        let json: serde_json::Value = serde_json::from_str(r#"{"ForceMaterial":"Shiny"}"#).unwrap();
        let err = Metadata::parse(&json).unwrap_err();
        assert!(err.message().contains("Unrecognized value 'Shiny'"));
    }

    #[test]
    fn rejects_bad_origin() {
        let json: serde_json::Value = serde_json::from_str(r#"{"Origin":[1,2]}"#).unwrap();
        assert!(Metadata::parse(&json).is_err());
    }
}
