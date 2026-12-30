//! Meshes for the 3D view: OBJ and glTF/GLB (self-contained: embedded or data-URI buffers),
//! read with craft-mesh, placed by their node hierarchy, then normalized to fit a unit sphere at
//! the origin, with normals, tangents and (when the file has none) generated UVs.

use std::collections::{HashMap, HashSet};

use craft_mesh::{Limits, Scene};
use materialcraft_geom::glam::{Vec2, Vec3, Vec4};
use materialcraft_geom::{Mesh, SubMesh};

use crate::{FormatError, Result};

/// Mesh file extensions [`load_mesh`] reads.
pub const MESH_EXTENSIONS: &[&str] = &["obj", "glb", "gltf"];

/// Largest mesh accepted (triangles).
const MAX_TRIANGLES: usize = 4_000_000;

/// Largest mesh accepted (vertices).
const MAX_VERTICES: usize = 3 * MAX_TRIANGLES;

/// What the readers may take from one file. Every attribute pool is bounded by the vertex limit
/// and the file's faces by the triangle limit, before anything is allocated for them.
fn limits() -> Limits {
    Limits { max_vertices: MAX_VERTICES, max_triangles: MAX_TRIANGLES, ..Limits::default() }
}

fn preview_limits() -> Limits {
    Limits { max_morph_targets: 0, ..limits() }
}

fn check_vertex_bound(current: usize, added: usize) -> Result<()> {
    if current.checked_add(added).is_none_or(|total| total > MAX_VERTICES) {
        return Err(bad("the mesh is too large"));
    }

    Ok(())
}

fn bad(msg: impl Into<String>) -> FormatError {
    FormatError::BadPackage(msg.into())
}

/// A reader error as the message the 3D view shows; every exceeded limit reads the same.
fn read_error(kind: &str, e: craft_mesh::Error) -> FormatError {
    match e {
        craft_mesh::Error::TooLarge(_) => bad("the mesh is too large"),
        e => bad(format!("{kind}: {e}")),
    }
}

/// Validate converted attributes before using them to compute normals, UVs or tangents.
fn finish(mut mesh: Mesh) -> Result<Mesh> {
    if mesh.positions.iter().any(|p| !p.is_finite()) {
        return Err(bad("the mesh has non-finite (NaN or infinite) positions"));
    }

    if mesh.normals.iter().any(|n| !n.is_finite()) {
        return Err(bad("the mesh has non-finite (NaN or infinite) normals"));
    }

    if mesh.uvs.iter().any(|u| !u.is_finite()) {
        return Err(bad("the mesh has non-finite (NaN or infinite) UVs"));
    }

    if mesh.indices.is_empty() || mesh.positions.is_empty() {
        return Err(bad("the mesh has no triangles"));
    }

    if mesh.normals.len() != mesh.positions.len() {
        mesh.compute_normals();
    }

    if mesh.uvs.len() != mesh.positions.len() || mesh.uvs.iter().all(|uv| *uv == mesh.uvs[0]) {
        mesh.uvs = box_uvs(&mesh);
    }

    // Tangents depend on the final UVs and normalized positions
    mesh.normalize_to(1.0);
    mesh.compute_tangents();
    mesh.validate().map_err(|error| bad(error.to_string()))?;

    Ok(mesh)
}

/// `mesh` as Wavefront OBJ text: positions, vertex colors, texture coordinates, normals and triangles
pub fn obj_text(mesh: &Mesh) -> Result<String> {
    let parts = vec![craft_mesh::Part { corners: corners(mesh, &mesh.indices), ..craft_mesh::Part::default() }];
    let scene = craft_mesh::Scene::from_meshes(vec![shared_mesh(mesh, parts)], Vec::new());
    craft_mesh::obj::write(&scene, None, &limits()).map_err(|e| read_error("OBJ", e))
}

/// An OBJ stored in a project must fit both the mesh reader and the package resource limit.
pub fn obj_resource(mesh: &Mesh) -> Result<materialcraft_core::ResourceBytes> {
    if mesh.triangle_count() > MAX_TRIANGLES || mesh.positions.len() > MAX_VERTICES {
        return Err(bad("the mesh is too large to reload as a project resource"));
    }

    let mut text = obj_text(mesh)?;
    if text.len() as u64 > crate::MAX_RESOURCE {
        return Err(bad("the OBJ is too large for a project resource, export the geometry to a separate file"));
    }

    // Resource snapshots share the writer's buffer through undo history
    text.shrink_to_fit();
    Ok(materialcraft_core::ResourceBytes::new(text.into_bytes()))
}

/// `mesh` as Wavefront OBJ text with one group per part, each using its material, and the MTL
/// library those materials live in, which the OBJ names `mtllib` (`(obj, mtl)`)
pub fn obj_with_materials(mesh: &Mesh, mtllib: &str) -> Result<(String, String)> {
    obj_with_assignments(mesh, mtllib, &[])
}

/// Export displayed group assignments as named matte materials. The graph textures stay in the project.
pub fn obj_with_assignments(mesh: &Mesh, mtllib: &str, added: &[materialcraft_geom::view::SceneMaterial]) -> Result<(String, String)> {
    use materialcraft_geom::view::View3d;

    // Resolve each group once, sharing one MTL entry across all parts assigned the same look
    let mut slots = [None; View3d::MAX_MATERIALS];
    let mut names = Vec::new();
    let mut groups = Vec::with_capacity(mesh.materials.len());
    for (index, name) in mesh.materials.iter().enumerate() {
        let assignment =
            if index < View3d::MAX_MATERIAL_GROUPS { added.iter().take(slots.len()).position(|material| material.parts.contains(name)) } else { None };
        let slot = if let Some(slot) = assignment {
            *slots[slot].get_or_insert_with(|| {
                names.push(added[slot].name.clone());
                names.len() - 1
            })
        } else {
            names.push(name.clone());
            names.len() - 1
        };
        groups.push(slot);
    }

    let parts = layered_parts(mesh, &groups, &mut names);

    // The graph supplies the textures for these matte materials
    let materials = names
        .into_iter()
        .map(|name| craft_mesh::Material { name, base_color: [1.0; 4], metallic: 0.0, roughness: 0.5, ..craft_mesh::Material::default() })
        .collect();
    let scene = craft_mesh::Scene::from_meshes(vec![shared_mesh(mesh, parts)], materials);
    craft_mesh::obj::write_with_mtl(&scene, mtllib, &limits()).map_err(|e| read_error("OBJ", e))
}

fn layered_parts(mesh: &Mesh, groups: &[usize], names: &mut Vec<String>) -> Vec<craft_mesh::Part> {
    let mut default = None;
    let mut make_part = |index: usize, source: Option<&SubMesh>, indices: &[u32]| {
        let name = source.map(|part| &part.name).filter(|name| !name.is_empty()).cloned().unwrap_or_else(|| format!("part_{}", index + 1));
        let material = source.and_then(|part| groups.get(part.material).copied()).unwrap_or_else(|| {
            *default.get_or_insert_with(|| {
                names.push("material".into());
                names.len() - 1
            })
        });

        craft_mesh::Part { name, material: Some(material), corners: corners(mesh, indices), ..craft_mesh::Part::default() }
    };

    if mesh.submeshes.is_empty() {
        return vec![make_part(0, None, &mesh.indices)];
    }

    // Imported and built-in meshes normally partition the entire index buffer
    let mut end = 0;
    let ordered = mesh.submeshes.iter().all(|part| {
        let contiguous = part.start == end && part.count.is_multiple_of(3);
        end = part.start.saturating_add(part.count);
        contiguous
    });
    if ordered && end as usize == mesh.indices.len() {
        return mesh
            .submeshes
            .iter()
            .enumerate()
            .map(|(index, part)| {
                let start = part.start as usize;
                make_part(index, Some(part), &mesh.indices[start..start + part.count as usize])
            })
            .collect();
    }

    // Match Mesh::material_of even when valid ranges overlap or start between triangles
    let mut owners = vec![usize::MAX; mesh.triangle_count()];
    for (index, part) in mesh.submeshes.iter().enumerate().rev() {
        let first = part.start.div_ceil(3) as usize;
        let end = part.start.saturating_add(part.count).div_ceil(3) as usize;
        if let Some(range) = owners.get_mut(first..end.min(mesh.triangle_count())) {
            range.fill(index);
        }
    }

    let mut start = 0;
    owners
        .chunk_by(|left, right| left == right)
        .enumerate()
        .map(|(index, run)| {
            let end = start + run.len() * 3;
            let part = make_part(index, mesh.submeshes.get(run[0]), &mesh.indices[start..end]);
            start = end;
            part
        })
        .collect()
}

/// The corners of the whole triangles in `indices`, each naming its vertex's UV and normal when the mesh has them
fn corners(mesh: &Mesh, indices: &[u32]) -> Vec<craft_mesh::Corner> {
    let (textured, shaded) = (mesh.uvs.len() == mesh.positions.len(), mesh.normals.len() == mesh.positions.len());
    indices
        .as_chunks::<3>()
        .0
        .iter()
        .flatten()
        .map(|&index| craft_mesh::Corner {
            position: index,
            uv: if textured { index } else { craft_mesh::NONE },
            normal: if shaded { index } else { craft_mesh::NONE },
        })
        .collect()
}

/// `mesh`'s vertex pools with `parts` as its faces
fn shared_mesh(mesh: &Mesh, parts: Vec<craft_mesh::Part>) -> craft_mesh::Mesh {
    let (textured, shaded) = (mesh.uvs.len() == mesh.positions.len(), mesh.normals.len() == mesh.positions.len());
    craft_mesh::Mesh {
        positions: mesh.positions.iter().map(|p| [f64::from(p.x), f64::from(p.y), f64::from(p.z)]).collect(),
        normals: if shaded { mesh.normals.iter().map(|n| [f64::from(n.x), f64::from(n.y), f64::from(n.z)]).collect() } else { Vec::new() },
        uv_sets: if textured { vec![mesh.uvs.iter().map(|u| [u.x, u.y]).collect()] } else { Vec::new() },
        colors: mesh.colors.iter().map(Vec4::to_array).collect(),
        parts,
        ..craft_mesh::Mesh::default()
    }
}

/// Parse a mesh file by extension.
pub fn load_mesh(name: &str, bytes: &[u8]) -> Result<Mesh> {
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();

    // Skip morph offsets before decoding because the preview uses only the base mesh
    let limits = preview_limits();

    // The view has no source folder for external file references
    let scene = match extension.as_str() {
        "obj" => craft_mesh::obj::read(bytes, &limits, &mut craft_mesh::no_external).map_err(|e| read_error("OBJ", e))?,
        "glb" | "gltf" => craft_mesh::gltf::read(bytes, &limits, &mut craft_mesh::no_external).map_err(|e| read_error("glTF", e))?,
        other => return Err(bad(format!("unsupported mesh format `{other}` (OBJ, glTF or GLB)"))),
    };

    let mesh = scene_mesh(&scene, &limits)?;
    drop(scene);

    finish(mesh)
}

/// Whether any value the file stored for a vertex is NaN or infinite. The reader drops the
/// triangles that reach a non-finite position; the view rejects the whole file instead, so a
/// damaged mesh is reported rather than shown with holes.
fn non_finite(scene: &Scene) -> Option<&'static str> {
    let f64s = |v: &[[f64; 3]]| v.iter().flatten().any(|x| !x.is_finite());
    if scene.meshes.iter().any(|mesh| f64s(&mesh.positions)) {
        return Some("positions");
    }

    if scene.meshes.iter().any(|mesh| f64s(&mesh.normals)) {
        return Some("normals");
    }

    if scene.meshes.iter().flat_map(|mesh| mesh.uv_sets.first()).any(|s| s.iter().flatten().any(|x| !x.is_finite())) {
        return Some("UVs");
    }

    if scene.meshes.iter().flat_map(|mesh| &mesh.colors).flatten().any(|value| !value.is_finite()) {
        return Some("vertex colors");
    }

    None
}

/// One triangle mesh of every placed mesh in the scene. Positions are transformed into world
/// space in `f64`, then centered and scaled to a unit-size box before conversion to `f32`, so a
/// placement far from the origin keeps its shape; [`load_mesh`] then normalizes to a unit sphere.
/// Normals and UVs are kept only when every placed mesh has them (otherwise [`load_mesh`]
/// computes normals and projects UVs for the whole mesh); the first UV set is used. Normals go
/// through the inverse transpose, and a mirrored placement has its winding reversed so its
/// triangles keep facing out.
fn scene_mesh(scene: &Scene, limits: &Limits) -> Result<Mesh> {
    if let Some(what) = non_finite(scene) {
        return Err(bad(format!("the mesh has non-finite (NaN or infinite) {what}")));
    }

    let instances = scene.instances(limits).map_err(|e| read_error("mesh", e))?;
    let mut world_positions = Vec::new();
    let mut normals = Vec::new();
    let mut uvs = Vec::new();
    let mut colors = Vec::new();
    let mut indices = Vec::new();
    let mut submeshes = Vec::new();
    let mut materials = Vec::new();
    let mut material_groups = HashMap::new();
    let mut used_material_names = HashSet::new();
    let authored_names: HashSet<_> = scene.materials.iter().map(|material| material.name.as_str()).collect();
    let mut next_suffix = 2;

    let mut instances = instances.into_iter().peekable();
    let mut next_unified = None;
    while let Some((index, world)) = instances.next() {
        let Some(mesh) = scene.meshes.get(index) else { continue };
        let unified = next_unified.take().unwrap_or_else(|| mesh.unified());
        let vertex_count = unified.positions.len();
        check_vertex_bound(world_positions.len(), vertex_count)?;
        let Ok(base) = u32::try_from(world_positions.len()) else { return Err(bad("the mesh is too large")) };

        // Match Mesh::append by filling uncolored instances with white only when colors exist
        if !unified.colors.is_empty() {
            colors.resize(world_positions.len(), Vec4::ONE);
            colors.extend(unified.colors.iter().copied().map(Vec4::from));
        }

        world_positions.extend(unified.positions.iter().map(|p| craft_mesh::transform_point(&world, *p)));
        if unified.normals.len() == vertex_count {
            normals.extend(unified.normals.iter().map(|q| to_vec3(craft_mesh::transform_normal(&world, *q))));
        }
        if unified.uvs.len() == vertex_count {
            uvs.extend(unified.uvs.iter().map(|t| Vec2::from(*t)));
        }

        let mirror = craft_mesh::is_mirror(&world);
        for (part, triangles) in mesh.parts.iter().zip(&unified.parts) {
            if triangles.is_empty() {
                continue;
            }

            if triangles.len() > MAX_TRIANGLES - indices.len() / 3 {
                return Err(bad("the mesh is too large"));
            }

            let start = indices.len() as u32;
            indices.extend(triangles.iter().flat_map(|triangle| {
                let [a, b, c] = triangle.map(|index| index + base);
                if mirror { [a, c, b] } else { [a, b, c] }
            }));

            let material = *material_groups.entry(part.material).or_insert_with(|| {
                let authored = part.material.and_then(|index| scene.materials.get(index)).filter(|material| !material.name.is_empty());
                let base = authored.map_or_else(
                    || part.material.map_or_else(|| "material".to_owned(), |index| format!("Material {}", index + 1)),
                    |material| material.name.clone(),
                );

                // Reserve authored names so a generated label cannot take one from a later part
                let name = if (authored.is_some() || !authored_names.contains(base.as_str())) && used_material_names.insert(base.clone()) {
                    base
                } else {
                    loop {
                        let candidate = format!("{base} ({next_suffix})");
                        next_suffix += 1;
                        if !authored_names.contains(candidate.as_str()) && used_material_names.insert(candidate.clone()) {
                            break candidate;
                        }
                    }
                };

                let slot = materials.len();
                materials.push(name);
                slot
            });
            let name = if part.name.is_empty() { materials[material].clone() } else { part.name.clone() };
            submeshes.push(SubMesh { name, material, start, count: indices.len() as u32 - start });
        }

        // Reuse one source across consecutive placements without holding several unified meshes
        if instances.peek().is_some_and(|(next, _)| *next == index) {
            next_unified = Some(unified);
        }
    }

    let positions = to_f32_positions(&world_positions);
    if !colors.is_empty() {
        colors.resize(positions.len(), Vec4::ONE);
    }

    Ok(Mesh { positions, normals, uvs, colors, indices, submeshes, materials, ..Mesh::default() })
}

/// Center and scale world-space positions in `f64`, then convert to `f32`. A unit quad whose
/// node sits at a large translation would otherwise collapse: at magnitude `2^25` the `f32`
/// spacing is 4, so the four corners round to one point and [`Mesh::normalize_to`] cannot
/// recover the shape.
fn to_f32_positions(world: &[[f64; 3]]) -> Vec<Vec3> {
    if world.is_empty() {
        return Vec::new();
    }

    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in world {
        for (i, &x) in p.iter().enumerate() {
            lo[i] = lo[i].min(x);
            hi[i] = hi[i].max(x);
        }
    }
    let center = [0, 1, 2].map(|i| (lo[i] + hi[i]) * 0.5);
    let extent = hi.iter().zip(&lo).map(|(h, l)| h - l).fold(0.0, f64::max);
    let scale = if extent.is_finite() && extent > 0.0 { 1.0 / extent } else { 1.0 };
    world.iter().map(|p| to_vec3([(p[0] - center[0]) * scale, (p[1] - center[1]) * scale, (p[2] - center[2]) * scale])).collect()
}

fn to_vec3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32)
}

/// Box-projected UVs: each vertex takes the plane of its normal's largest axis.
fn box_uvs(mesh: &Mesh) -> Vec<Vec2> {
    let (lo, hi) = mesh.bounds();
    let size = (hi - lo).max_element().max(1e-6);
    mesh.positions
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let q = (*p - lo) / size;
            let n = mesh.normals.get(i).copied().unwrap_or(Vec3::Y).abs();
            if n.x >= n.y && n.x >= n.z {
                Vec2::new(q.z, 1.0 - q.y)
            } else if n.y >= n.z {
                Vec2::new(q.x, q.z)
            } else {
                Vec2::new(q.x, 1.0 - q.y)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mesh_written_as_obj_loads_back_as_it_was() {
        let mesh = materialcraft_geom::primitives::torus(1.0, 0.35, 12, 6);

        let loaded = load_mesh("torus.obj", obj_text(&mesh).unwrap().as_bytes()).unwrap();

        assert_eq!((loaded.triangle_count(), loaded.vertex_count()), (mesh.triangle_count(), mesh.vertex_count()));

        // Compare reindexed meshes within their own centered, scaled bounds
        let (loaded_low, loaded_high) = loaded.bounds();
        let (mesh_low, mesh_high) = mesh.bounds();
        let scale = (loaded_high - loaded_low).length() / (mesh_high - mesh_low).length();
        let (loaded_center, mesh_center) = ((loaded_low + loaded_high) * 0.5, (mesh_low + mesh_high) * 0.5);

        for (&loaded_corner, &mesh_corner) in loaded.indices.iter().zip(&mesh.indices) {
            let (a, b) = (loaded_corner as usize, mesh_corner as usize);
            assert!((loaded.positions[a] - loaded_center - (mesh.positions[b] - mesh_center) * scale).length() < 1e-4);
            assert!((loaded.normals[a] - mesh.normals[b]).length() < 1e-4);
            assert!((loaded.uvs[a] - mesh.uvs[b]).length() < 1e-5, "the texture is not flipped on the way");
        }
    }

    #[test]
    fn obj_quad_loads_with_uvs_and_tangents() {
        let obj = b"v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nf 1/1 2/2 3/3 4/4\n";
        let mesh = load_mesh("quad.obj", obj).unwrap();

        assert_eq!(mesh.triangle_count(), 2);
        assert_eq!(mesh.tangents.len(), mesh.positions.len());
        assert!(mesh.radius() <= 1.0 + 1e-4);

        // A mesh without UVs gets projected ones
        let mesh = load_mesh("tri.obj", b"v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();

        assert!(mesh.uvs.iter().any(|u| *u != mesh.uvs[0]));
    }

    #[test]
    fn uncolored_instances_stay_white_beside_colored_vertices() {
        let obj = b"v 0 0 0 1 0 0\nv 1 0 0 1 0 0\nv 0 1 0 1 0 0\nf 1 2 3\n";
        let mut source = craft_mesh::obj::read(obj, &limits(), &mut craft_mesh::no_external).unwrap();
        let colored = source.meshes.remove(0);
        let mut bare = colored.clone();
        bare.colors.clear();
        let scene = Scene::from_meshes(vec![bare.clone(), colored, bare], Vec::new());

        let mesh = finish(scene_mesh(&scene, &limits()).unwrap()).unwrap();
        let exported = obj_text(&mesh).unwrap();
        let reloaded = load_mesh("mixed.obj", exported.as_bytes()).unwrap();

        assert_eq!(mesh.colors.len(), mesh.positions.len());
        assert_eq!(&mesh.colors[..3], &[Vec4::ONE; 3]);
        assert_eq!(&mesh.colors[3..6], &[Vec4::new(1.0, 0.0, 0.0, 1.0); 3]);
        assert_eq!(&mesh.colors[6..], &[Vec4::ONE; 3]);
        assert_eq!(reloaded.colors, mesh.colors);
    }

    #[test]
    fn imported_obj_triangles_keep_their_material_groups() {
        let obj = b"v 0 0 0\nv 1 0 0\nv 0 1 0\nv 1 1 0\nusemtl paint\nf 1 2 3\nusemtl metal\nf 2 4 3\n";

        let mesh = load_mesh("parts.obj", obj).unwrap();
        let group = |triangle| mesh.material_of(triangle).map(|group| mesh.materials[group].as_str());

        assert_eq!(group(0), Some("paint"));
        assert_eq!(group(1), Some("metal"));
    }

    /// A glTF with 4 vertices (positions given by `positions`, optional UVs) and the given indices.
    fn gltf_json(positions: [[f32; 3]; 4], uvs: Option<[[f32; 2]; 4]>, indices: &[u16]) -> Vec<u8> {
        use base64::Engine as _;
        let mut buffer: Vec<u8> = positions.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        let uv_offset_bytes = buffer.len();
        if let Some(uvs) = uvs {
            buffer.extend(uvs.iter().flatten().flat_map(|f| f.to_le_bytes()));
        }
        let index_offset_bytes = buffer.len();
        buffer.extend(indices.iter().flat_map(|i| i.to_le_bytes()));
        let encoded_buffer = base64::engine::general_purpose::STANDARD.encode(&buffer);
        let uv_attr = if uvs.is_some() { r#","TEXCOORD_0":1"# } else { "" };
        let uv_view = if uvs.is_some() { format!(r#"{{"buffer":0,"byteOffset":{uv_offset_bytes},"byteLength":32}},"#) } else { String::new() };
        let uv_acc = if uvs.is_some() { r#"{"bufferView":1,"componentType":5126,"count":4,"type":"VEC2"},"# } else { "" };

        // View/accessor layout: with UVs, views are [positions, uv, indices] and accessors [positions, uv, indices]
        let idx_view = if uvs.is_some() { 2 } else { 1 };
        let idx_acc = if uvs.is_some() { 2 } else { 1 };
        format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0{uv_attr}}},"indices":{idx_acc}}}]}}],
"accessors":[{{"bufferView":0,"componentType":5126,"count":4,"type":"VEC3","min":[-1e9,-1e9,-1e9],"max":[1e9,1e9,1e9]}},{uv_acc}{{"bufferView":{idx_view},"componentType":5123,"count":{},"type":"SCALAR"}}],
"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":48}},{uv_view}{{"buffer":0,"byteOffset":{index_offset_bytes},"byteLength":{}}}],
"buffers":[{{"byteLength":{},"uri":"data:application/octet-stream;base64,{encoded_buffer}"}}]}}"#,
            indices.len(),
            indices.len() * 2,
            buffer.len()
        )
        .into_bytes()
    }

    const QUAD: [[f32; 3]; 4] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];

    #[test]
    fn imported_gltf_primitives_keep_their_named_materials() {
        let mut json: serde_json::Value = serde_json::from_slice(&gltf_json(QUAD, None, &[0, 1, 2])).unwrap();
        let primitive = json["meshes"][0]["primitives"][0].clone();
        json["meshes"][0]["primitives"] = serde_json::json!([primitive, primitive]);
        json["meshes"][0]["primitives"][0]["material"] = serde_json::json!(0);
        json["meshes"][0]["primitives"][1]["material"] = serde_json::json!(1);
        json["materials"] = serde_json::json!([{"name": "Paint"}, {"name": "Metal"}]);

        let mesh = load_mesh("parts.gltf", &serde_json::to_vec(&json).unwrap()).unwrap();
        let group = |triangle| mesh.material_of(triangle).map(|group| mesh.materials[group].as_str());

        assert_eq!(group(0), Some("Paint"));
        assert_eq!(group(1), Some("Metal"));
    }

    #[test]
    fn imported_gltf_materials_with_the_same_name_can_be_assigned_separately() {
        let mut json: serde_json::Value = serde_json::from_slice(&gltf_json(QUAD, None, &[0, 1, 2])).unwrap();
        let primitive = json["meshes"][0]["primitives"][0].clone();
        let primitives: Vec<_> = [0, 1, 0, 2, 3]
            .map(|material| {
                let mut primitive = primitive.clone();
                primitive["material"] = serde_json::json!(material);
                primitive
            })
            .into();
        json["meshes"][0]["primitives"] = serde_json::json!(primitives);
        json["materials"] = serde_json::json!([{"name": "Paint"}, {"name": "Paint"}, {"name": "Material 4"}, {}]);

        let mesh = load_mesh("parts.gltf", &serde_json::to_vec(&json).unwrap()).unwrap();
        let group = |triangle| mesh.material_of(triangle).map(|group| mesh.materials[group].as_str());

        assert_eq!(group(0), Some("Paint"));
        assert_ne!(group(0), group(1), "separate source materials need separate assignment names");
        assert_eq!(group(0), group(2), "reusing the same source material must reuse its group");
        assert_eq!(group(3), Some("Material 4"));
        assert_ne!(group(3), group(4), "generated names must also be distinct");
    }

    #[test]
    fn gltf_preview_skips_morph_targets_and_keeps_base_geometry() {
        let base = gltf_json(QUAD, None, &[0, 1, 2, 0, 2, 3]);
        let mut with_target: serde_json::Value = serde_json::from_slice(&base).unwrap();
        // Reuse the valid position accessor as this generated fixture's displacement offsets.
        with_target["meshes"][0]["primitives"][0]["targets"] = serde_json::json!([{ "POSITION": 0 }]);
        let bytes = serde_json::to_vec(&with_target).unwrap();
        let default_scene = craft_mesh::gltf::read(&bytes, &limits(), &mut craft_mesh::no_external).unwrap();
        assert_eq!(default_scene.meshes[0].morph_targets.len(), 1, "the fixture contains a readable target");
        let preview_limits = preview_limits();
        let preview_scene = craft_mesh::gltf::read(&bytes, &preview_limits, &mut craft_mesh::no_external).unwrap();
        assert!(preview_scene.meshes[0].morph_targets.is_empty());
        let normal = load_mesh("base.gltf", &base).unwrap();
        let morphed = load_mesh("target.gltf", &bytes).unwrap();
        assert_eq!(morphed.positions, normal.positions);
        assert_eq!(morphed.indices, normal.indices);
    }

    #[test]
    fn obj_with_excess_vertices_is_rejected() {
        let mut obj = String::from("v 0 0 0\nv 1 0 0\nv 0 1 0\n");
        for _ in 0..3 * MAX_TRIANGLES {
            obj.push_str("v 1 0 0\n");
        }
        obj.push_str("f 1 2 3\n");

        let e = load_mesh("excess.obj", obj.as_bytes()).unwrap_err();

        assert!(matches!(&e, FormatError::BadPackage(msg) if msg == "the mesh is too large"), "{e:?}");
    }

    #[test]
    fn gltf_primitives_sharing_a_large_accessor_stay_bounded() {
        use base64::Engine as _;

        // Shared accessors must count only vertices used by triangles
        const COUNT: usize = 100_000;
        let mut buffer = vec![0u8; COUNT * 12];

        // Give the referenced triangle non-degenerate positions
        for (i, v) in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].iter().enumerate() {
            buffer[i * 12..i * 12 + 12].copy_from_slice(&v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<_>>());
        }
        buffer.extend([0u16, 1, 2].iter().flat_map(|i| i.to_le_bytes()));
        let encoded_buffer = base64::engine::general_purpose::STANDARD.encode(&buffer);
        let primitive = r#"{"attributes":{"POSITION":0},"indices":1}"#;
        let primitives = (0..121).map(|_| primitive).collect::<Vec<_>>().join(",");
        let gltf = format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],
"meshes":[{{"primitives":[{primitives}]}}],
"accessors":[{{"bufferView":0,"componentType":5126,"count":{COUNT},"type":"VEC3","min":[0.0,0.0,0.0],"max":[1.0,1.0,0.0]}},{{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}}],
"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":{}}},{{"buffer":0,"byteOffset":{},"byteLength":6}}],
"buffers":[{{"byteLength":{},"uri":"data:application/octet-stream;base64,{encoded_buffer}"}}]}}"#,
            COUNT * 12,
            COUNT * 12,
            buffer.len()
        );
        let mesh = load_mesh("shared.gltf", gltf.as_bytes()).unwrap();

        assert_eq!(mesh.positions.len(), 3);
        assert_eq!(mesh.triangle_count(), 121);
    }

    #[test]
    fn obj_non_finite_normals_and_uvs_never_reach_the_mesh() {
        // Dropped invalid OBJ attributes are replaced with finite fallbacks
        for obj in
            [&b"v 0 0 0\nv 1 0 0\nv 0 1 0\nvn nan 0 1\nf 1//1 2//1 3//1\n"[..], &b"v 0 0 0\nv 1 0 0\nv 0 1 0\nvt nan 0\nvt 1 0\nvt 0 1\nf 1/1 2/2 3/3\n"[..]]
        {
            let mesh = load_mesh("x.obj", obj).unwrap();

            assert!(mesh.normals.iter().all(|n| n.is_finite()) && mesh.uvs.iter().all(|u| u.is_finite()), "{mesh:?}");
        }

        // A triangle on a NaN position is dropped; with nothing left the file is refused
        assert!(load_mesh("x.obj", b"v 0 0 0\nv 1 0 0\nv nan 1 0\nf 1 2 3\n").is_err());
    }

    /// [`QUAD`] with the given vertex normals, placed by one node.
    fn gltf_with_normals(normals: [[f32; 3]; 4]) -> Vec<u8> {
        use base64::Engine as _;
        let indices: [u16; 6] = [0, 1, 2, 0, 2, 3];
        let mut buffer: Vec<u8> = QUAD.iter().flatten().flat_map(|f| f.to_le_bytes()).collect();
        buffer.extend(normals.iter().flatten().flat_map(|f| f.to_le_bytes()));
        buffer.extend(indices.iter().flat_map(|i| i.to_le_bytes()));
        let encoded_buffer = base64::engine::general_purpose::STANDARD.encode(&buffer);
        format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],"nodes":[{{"mesh":0}}],
"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1}},"indices":2}}]}}],
"accessors":[{{"bufferView":0,"componentType":5126,"count":4,"type":"VEC3","min":[-1e9,-1e9,-1e9],"max":[1e9,1e9,1e9]}},{{"bufferView":1,"componentType":5126,"count":4,"type":"VEC3"}},{{"bufferView":2,"componentType":5123,"count":6,"type":"SCALAR"}}],
"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":48}},{{"buffer":0,"byteOffset":48,"byteLength":48}},{{"buffer":0,"byteOffset":96,"byteLength":12}}],
"buffers":[{{"byteLength":{},"uri":"data:application/octet-stream;base64,{encoded_buffer}"}}]}}"#,
            buffer.len()
        )
        .into_bytes()
    }

    /// `gltf` with its one placing node replaced by `node`.
    fn placed(gltf: Vec<u8>, node: &str) -> Vec<u8> {
        let base = String::from_utf8(gltf).unwrap();
        let out = base.replace(r#""nodes":[{"mesh":0}]"#, &format!(r#""nodes":[{node}]"#));

        assert_ne!(base, out, "the node was not replaced");
        out.into_bytes()
    }

    #[test]
    fn gltf_non_finite_normals_are_rejected() {
        let mut nan_normals = [[0.0f32, 0.0, 1.0]; 4];
        nan_normals[2][0] = f32::NAN;

        assert!(load_mesh("x.gltf", &gltf_with_normals(nan_normals)).is_err());

        let mut inf_normals = [[0.0f32, 0.0, 1.0]; 4];
        inf_normals[1][2] = f32::INFINITY;

        assert!(load_mesh("x.gltf", &gltf_with_normals(inf_normals)).is_err());
    }

    #[test]
    fn a_far_translation_keeps_the_quads_shape() {
        // At 2^25, f32 conversion before centering would collapse the unit quad
        let local = load_mesh("quad.gltf", &gltf_json(QUAD, None, &[0, 1, 2, 0, 2, 3])).unwrap();
        let far = 33_554_432.0;
        let placed = placed(gltf_json(QUAD, None, &[0, 1, 2, 0, 2, 3]), &format!(r#"{{"mesh":0,"translation":[{far},{far},0]}}"#));
        let distant = load_mesh("far.gltf", &placed).unwrap();

        let local_extent = extent(&local);
        let distant_extent = extent(&distant);

        assert_eq!(distant.triangle_count(), local.triangle_count());
        assert!((distant_extent - local_extent).length() < 1e-4, "local={local_extent} far={distant_extent}");
        for (a, b) in local.positions.iter().zip(&distant.positions) {
            assert!(a.distance(*b) < 1e-4, "local={a} far={b}");
        }
    }

    #[test]
    fn normals_follow_a_non_uniform_scale_by_the_inverse_transpose() {
        // Stretched twice along x, a (1,1,0) normal leans towards y: (0.5,1,0), normalised
        let gltf = placed(gltf_with_normals([[1.0, 1.0, 0.0]; 4]), r#"{"mesh":0,"scale":[2,1,1]}"#);
        let mesh = load_mesh("x.gltf", &gltf).unwrap();
        let want = Vec3::new(0.5, 1.0, 0.0).normalize();

        assert!(mesh.normals.iter().all(|n| n.distance(want) < 1e-5), "{:?}", mesh.normals);
    }

    #[test]
    fn a_mirrored_placement_keeps_its_triangles_facing_out() {
        let gltf = placed(gltf_with_normals([[0.0, 0.0, 1.0]; 4]), r#"{"mesh":0,"scale":[-1,1,1]}"#);
        let mesh = load_mesh("x.gltf", &gltf).unwrap();
        for tri in mesh.indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|k| mesh.positions[tri[k] as usize]);
            let face = (b - a).cross(c - a);

            assert!(face.dot(mesh.normals[tri[0] as usize]) > 0.0, "triangle {tri:?} faces in");
        }
    }

    #[test]
    fn a_placed_mesh_without_uvs_still_gets_projected_ones() {
        // Two meshes: one with varied UVs, one with none, side by side
        let uvs = [[0.0f32, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let base = String::from_utf8(gltf_json(QUAD, Some(uvs), &[0, 1, 2, 0, 2, 3])).unwrap();
        let with = r#""meshes":[{"primitives":[{"attributes":{"POSITION":0,"TEXCOORD_0":1},"indices":2}]}]"#;

        assert!(base.contains(with));

        let two = base
            .replace(with, r#""meshes":[{"primitives":[{"attributes":{"POSITION":0,"TEXCOORD_0":1},"indices":2}]},{"primitives":[{"attributes":{"POSITION":0},"indices":2}]}]"#)
            .replace(r#""scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}]"#, r#""scenes":[{"nodes":[0,1]}],"nodes":[{"mesh":0},{"mesh":1,"translation":[2,0,0]}]"#);
        let mesh = load_mesh("two.gltf", two.as_bytes()).unwrap();

        assert_eq!(mesh.positions.len(), 8);
        let second = &mesh.uvs[4..];
        assert!(second.iter().any(|u| *u != second[0]), "the mesh without UVs got one constant UV: {second:?}");
    }

    #[test]
    fn a_bad_index_drops_its_whole_triangle_and_later_ones_keep_their_vertices() {
        // Triangles: (0,1,2), (0,1,9) out of range, (0,2,3)
        let mesh = load_mesh("x.gltf", &gltf_json(QUAD, None, &[0, 1, 2, 0, 1, 9, 0, 2, 3])).unwrap();

        assert_eq!(mesh.indices, vec![0, 1, 2, 0, 2, 3]);

        // An index count that is not a multiple of 3 drops only the partial triangle
        let mesh = load_mesh("x.gltf", &gltf_json(QUAD, None, &[0, 1, 2, 0, 2, 3, 1, 2])).unwrap();

        assert_eq!(mesh.indices, vec![0, 1, 2, 0, 2, 3]);
    }

    #[test]
    fn non_finite_positions_normals_and_uvs_are_rejected_before_processing() {
        let mut nan_pos = QUAD;
        nan_pos[2][0] = f32::NAN;
        let e = load_mesh("x.gltf", &gltf_json(nan_pos, None, &[0, 1, 2, 0, 2, 3])).unwrap_err();

        assert!(e.to_string().contains("non-finite"), "{e}");

        let mut nan_uv = [[0.0f32, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        nan_uv[1][1] = f32::NAN;
        let e = load_mesh("x.gltf", &gltf_json(QUAD, Some(nan_uv), &[0, 1, 2, 0, 2, 3])).unwrap_err();

        assert!(e.to_string().contains("non-finite"), "{e}");
    }

    #[test]
    fn bad_meshes_are_errors() {
        assert!(load_mesh("x.obj", b"").is_err());
        assert!(load_mesh("x.glb", b"glTF garbage").is_err());
        assert!(load_mesh("x.fbx", b"").is_err());
        assert!(load_mesh("x.obj", b"v 0 0 0\nf 1 2 3\n").is_err());
    }

    /// [`gltf_json`]'s quad with its scene's root nodes and node list replaced.
    fn gltf_with_nodes(roots: &str, nodes: &str) -> Vec<u8> {
        let base = String::from_utf8(gltf_json(QUAD, None, &[0, 1, 2, 0, 2, 3])).unwrap();
        let placed = base.replace(r#""scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}]"#, &format!(r#""scenes":[{{"nodes":{roots}}}],"nodes":{nodes}"#));

        assert_ne!(base, placed, "the node list was not replaced");
        placed.into_bytes()
    }

    fn extent(mesh: &Mesh) -> Vec3 {
        let (lo, hi) = mesh.bounds();
        hi - lo
    }

    #[test]
    fn gltf_meshes_take_their_parent_nodes_transforms() {
        // The quad sits under a parent that stretches it three times taller
        let nested = gltf_with_nodes("[0]", r#"[{"scale":[1,3,1],"children":[1]},{"mesh":0}]"#);
        let mesh = load_mesh("nested.gltf", &nested).unwrap();
        let size = extent(&mesh);

        assert!((size.y / size.x - 3.0).abs() < 1e-4, "{size}");

        // A mesh placed twice is drawn twice
        let twice = gltf_with_nodes("[0,1]", r#"[{"mesh":0},{"mesh":0,"translation":[5,0,0]}]"#);

        assert_eq!(load_mesh("twice.gltf", &twice).unwrap().triangle_count(), 4);

        // Nodes outside the scene are not drawn
        let unplaced = gltf_with_nodes("[0]", r#"[{"mesh":0},{"mesh":0,"translation":[5,0,0]}]"#);

        assert_eq!(load_mesh("one.gltf", &unplaced).unwrap().triangle_count(), 2);
    }

    #[test]
    fn glb_container_loads() {
        let json = String::from_utf8(gltf_json(QUAD, None, &[0, 1, 2, 0, 2, 3])).unwrap();
        let glb = craft_mesh::gltf::glb_container(json.as_bytes(), &[]).unwrap();

        assert_eq!(load_mesh("quad.GLB", &glb).unwrap().triangle_count(), 2);
    }

    #[test]
    fn obj_polygons_split_corners_and_material_libraries() {
        // Missing material libraries must not discard usable UVs
        let obj = b"mtllib missing.mtl\nv 0 0 0\nv 1 0 0\nv 1.5 1 0\nv 0.5 2 0\nv -0.5 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0.5 1\nvt 0 1\nusemtl paint\nf 1/1 2/2 3/3 4/4 5/5\n";
        let mesh = load_mesh("penta.obj", obj).unwrap();

        assert_eq!(mesh.triangle_count(), 3);

        // OBJ stores v up; the view uses v down
        assert!(mesh.uvs.iter().any(|u| (u.y - 1.0).abs() < 1e-6));
        assert!(mesh.uvs.iter().any(|u| u.y.abs() < 1e-6));
    }

    #[test]
    fn reader_errors_read_as_the_views_messages() {
        let e = read_error("OBJ", craft_mesh::Error::TooLarge("vertices".into()));

        assert!(matches!(&e, FormatError::BadPackage(msg) if msg == "the mesh is too large"), "{e:?}");

        let e = read_error("OBJ", craft_mesh::Error::Malformed("bad face".into()));

        assert!(e.to_string().contains("OBJ: bad face"), "{e}");
    }

    #[test]
    fn vertex_bound_allows_three_vertices_per_triangle() {
        assert!(check_vertex_bound(0, 3 * MAX_TRIANGLES).is_ok());
        assert!(check_vertex_bound(0, 3 * MAX_TRIANGLES + 1).is_err());
    }

    #[test]
    fn layered_export_keeps_every_triangle_once_across_gaps_and_overlaps() {
        let mut mesh = materialcraft_geom::primitives::cube(1.0);
        mesh.materials = vec!["Metal".into(), "Paint".into()];
        mesh.submeshes =
            vec![SubMesh { name: "Offset".into(), material: 0, start: 1, count: 6 }, SubMesh { name: "Overlap".into(), material: 1, start: 6, count: 6 }];
        mesh.validate().unwrap();
        let added = materialcraft_geom::view::SceneMaterial { name: "Clay".into(), parts: vec!["Metal".into()], ..Default::default() };

        let (obj, _) = obj_with_assignments(&mesh, "studio.mtl", &[added]).unwrap();
        let loaded = load_mesh("studio.obj", obj.as_bytes()).unwrap();

        assert_eq!(loaded.triangle_count(), mesh.triangle_count());
        for triangle in 0..mesh.triangle_count() {
            let name = &loaded.materials[loaded.material_of(triangle).unwrap()];
            match mesh.material_of(triangle) {
                Some(0) => assert_eq!(name, "Clay"),
                Some(1) => assert_eq!(name, "Paint"),
                _ => assert!(name != "Clay" && name != "Paint"),
            }
        }
    }

    #[test]
    fn obj_text_preserves_material_and_attribute_parity() {
        let positions = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
        let normals = vec![Vec3::Z; 3];
        let uvs = vec![Vec2::new(0.0, 0.25), Vec2::new(1.0, 0.25), Vec2::new(0.0, 0.75)];
        let mesh = Mesh::from_parts(positions.clone(), Some(normals.clone()), uvs, vec![0, 1, 2], "material").unwrap();
        let text = obj_text(&mesh).unwrap();

        assert!(!text.contains("mtllib") && !text.contains("usemtl"));
        assert!(!text.contains("\no ") && !text.contains("\ng ") && !text.contains("\ns "));
        assert!(text.contains("vt 0 0.75\n"), "OBJ flips v: {text}");
        assert!(text.contains("f 1/1/1 2/2/2 3/3/3\n"), "{text}");

        let without_uvs = Mesh { positions: positions.clone(), normals, indices: vec![0, 1, 2], ..Mesh::default() };
        let no_uv_text = obj_text(&without_uvs).unwrap();
        assert!(!no_uv_text.contains("vt "));
        assert!(no_uv_text.contains("f 1//1 2//2 3//3\n"), "{no_uv_text}");

        let positions_only = Mesh { positions, indices: vec![0, 1, 2], ..Mesh::default() };
        let pos_only_text = obj_text(&positions_only).unwrap();
        assert!(!pos_only_text.contains("vt ") && !pos_only_text.contains("vn "));
        assert!(pos_only_text.contains("f 1 2 3\n"), "{pos_only_text}");
    }

    #[test]
    fn obj_text_propagates_shared_writer_refusals() {
        assert!(obj_text(&Mesh::default()).is_err());

        let invalid = Mesh { positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y], indices: vec![0, 1, 99], ..Mesh::default() };
        assert!(obj_text(&invalid).is_err());
    }
}
