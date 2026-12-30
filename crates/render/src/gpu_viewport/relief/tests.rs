use std::sync::Arc;

use craft_texture::{Image, Kind};
use materialcraft_core::OutputFormat;
use materialcraft_geom::Mesh;
use materialcraft_geom::glam::Vec4;
use materialcraft_geom::view::View3d;
use materialcraft_nodes::atomic::MaterialImage;

use super::*;
use crate::gpu_viewport::{CHANNELS, GpuViewport, geometry, tests::compute_device};
use crate::{Lighting, Relief, Scene, Settings, relief_triangles};

/// A resident gray height on `device`, a sawtooth with steep slopes and wrap cliffs
fn resident(device: &craft_gpu_device::Opened, size: [u32; 2], seed: u32) -> MaterialImage {
    resident_height(device, size, |x, y| ((x * 7 + y * 13 + seed) % 41) as f32 / 40.0)
}

/// The gray height `height` of each texel, resident on `device`
fn resident_height(device: &craft_gpu_device::Opened, size: [u32; 2], height: impl Fn(u32, u32) -> f32 + Sync) -> MaterialImage {
    let image = Image::gray(size[0], size[1], height);
    let plane = crate::compute::material_device::gray_plane(&device.device, &device.queue, device.health.clone(), size, image.data());
    MaterialImage::new(size, Kind::Gray, OutputFormat::F32, plane, || None)
}

/// The bytes of `buffer` as `T`s
fn read<T: bytemuck::Pod>(raised: &DeviceRelief, buffer: &wgpu::Buffer) -> Vec<T> {
    let readback = raised.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Relief test readback"),
        size: buffer.size(),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = raised.device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(buffer, 0, &readback, 0, buffer.size());
    let submission = raised.queue.submit([encoder.finish()]);
    read_submitted(&raised.device, &raised.health, submission, &readback, || false, |bytes| Some(bytemuck::pod_collect_to_vec(bytes))).unwrap()
}

/// A cube (vertices of several faces share each corner spot) and a sphere, raised at a level
/// other than one half with repeats that are not whole numbers, shaded by the raised surface and
/// by the kept normals: the device's vertices match the host relief raised from the same reduced
/// height within float rounding, its tangents are unit and perpendicular to the normals (the kept
/// ones under a normal map), its tree's boxes are bit for bit the host refit of its own
/// positions, its bounds are those of its positions, and the host copy it gives on request is the
/// host path's relief exactly
#[test]
fn a_relief_raised_on_the_device_matches_the_host_relief() {
    let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(device) = compute_device() else { return };

    let budget = relief_triangles(&View3d::default());
    let (relief, repeats) = (Relief { depth: 0.07, level: 0.3 }, [1.5, 2.25]);
    for id in ["cube", "sphere"] {
        let base = Arc::new(Scene::builtin(id));

        // Larger than the side a relief samples at whole-number ratios, so the host path reduces it like the device
        let height = resident(&device, [1024, 512], 0);
        for uses_normal_map in [false, true] {
            let case = format!("{id}, normal map {uses_normal_map}");
            let raised = Arc::new(base.with_height_on_device(&height, uses_normal_map, relief, repeats, budget).expect("the device did not raise the relief"));
            let on_device = raised.on_device.as_ref().unwrap();

            // The host path reads the same reduction back and raises the mesh from it
            let reduced = height.plane.reduced_gray(crate::RELIEF_HEIGHT_SIDE).unwrap();
            let expected = base.with_changing_height(&reduced, uses_normal_map, relief, repeats, budget).unwrap();
            let host = raised.on_host().unwrap();
            assert!(host.mesh == expected.mesh, "{case}: the host copy differs from the host path's relief");

            let rows: Vec<[[f32; 4]; 4]> = read(on_device, &on_device.vertices);
            assert_eq!(rows.len(), expected.mesh.positions.len(), "{case}");
            let tolerance = 1e-5 * base.radius;
            for (index, row) in rows.iter().enumerate() {
                let position = Vec4::from(row[0]).truncate();
                assert!((position - expected.mesh.positions[index]).abs().max_element() <= tolerance, "{case}: vertex {index} at {position}");

                // Face normals of nearly equal corners: the rounding grows by the corners' distance over the edge length
                let normal = Vec4::from(row[1]).truncate();
                assert!((normal - expected.mesh.normals[index]).abs().max_element() <= 1e-3, "{case}: normal {index} {normal}");
                let tangent = Vec4::from(row[2]).truncate();
                let perpendicular_unit = tangent.dot(normal).abs() <= 1e-5 && (tangent.length() - 1.0).abs() <= 1e-5;
                assert!(uses_normal_map || perpendicular_unit, "{case}: tangent {index} {tangent}");
            }

            // With the kept normals the tangents are the kept ones
            if uses_normal_map {
                assert!(rows.iter().zip(&expected.mesh.tangents).all(|(row, host)| Vec4::from(row[2]) == *host), "{case}: the kept tangents moved");
            }

            // The boxes are min and max of the device's positions, so the host refit of those positions gives the same bits
            let mut moved = Mesh::clone(&raised.mesh);
            moved.positions = rows.iter().map(|row| Vec4::from(row[0]).truncate()).collect();
            let refitted = Bvh::clone(&raised.bvh).into_layout().refit(&moved).unwrap();
            let nodes: Vec<[[u32; 4]; 3]> = read(on_device, &on_device.nodes);
            assert!(nodes == geometry::node_rows(&refitted), "{case}: the device tree differs from the host refit");
            assert_eq!(raised.bounds, moved.bounds(), "{case}");
        }
    }
}

/// With the raised surface's normals the host computes MikkTSpace tangents, which follow the raised
/// surface along U; the device keeps the subdivided tangents made perpendicular to the normal. Under
/// a gentle height on a plane (slopes below a quarter both ways) the two part by the raise's small
/// bend, not by a turn, and keep their handedness
#[test]
fn a_relief_raised_on_the_device_keeps_tangents_near_the_host_mikktspace_tangents() {
    let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(device) = compute_device() else { return };

    // A full sine period along each axis avoids a wrap discontinuity
    // Whole-number downsampling ratios give the same reduction on host and device
    let (relief, repeats, size) = (Relief { depth: 0.07, level: 0.3 }, [1.5, 2.25], [1024, 512]);
    let wave = |texel: u32, side: u32| (std::f32::consts::TAU * texel as f32 / side as f32).sin();
    let height = resident_height(&device, size, |x, y| 0.5 + 0.25 * (wave(x, size[0]) + wave(y, size[1])));
    let base = Arc::new(Scene::builtin("plane"));
    let budget = relief_triangles(&View3d::default());
    let raised = base.with_height_on_device(&height, false, relief, repeats, budget).expect("the device did not raise the relief");
    let on_device = raised.on_device.as_ref().unwrap();
    let reduced = height.plane.reduced_gray(crate::RELIEF_HEIGHT_SIDE).unwrap();
    let expected = base.with_changing_height(&reduced, false, relief, repeats, budget).unwrap();

    let rows: Vec<[[f32; 4]; 4]> = read(on_device, &on_device.vertices);
    let deviation = rows
        .iter()
        .zip(&expected.mesh.tangents)
        .map(|(row, host)| Vec4::from(row[2]).truncate().dot(host.truncate()).clamp(-1.0, 1.0).acos().to_degrees())
        .fold(0.0f32, f32::max);
    let same_handedness = rows.iter().zip(&expected.mesh.tangents).all(|(row, host)| (row[2][3] < 0.0) == (host.w < 0.0));
    eprintln!("largest tangent deviation from the host's MikkTSpace tangent: {deviation:.3} degrees");

    // The bend at these slopes is about 1.1 degrees on an RTX 5090; a turn would be a right angle
    assert_eq!(rows.len(), expected.mesh.tangents.len());
    assert!(deviation <= 5.0, "a tangent is {deviation:.2} degrees from the host's MikkTSpace tangent");
    assert!(same_handedness, "a tangent's handedness differs from the host's");
}

#[test]
fn a_texel_center_does_not_sample_its_nonfinite_neighbor() {
    let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(device) = compute_device() else { return };
    let mut mesh = materialcraft_geom::primitives::plane(1.0, 1);
    mesh.uvs.fill(materialcraft_geom::glam::Vec2::new(0.25, 0.5));
    let base = Arc::new(Scene::new(mesh));
    let height = resident_height(&device, [2, 1], |x, _| if x == 0 { 0.25 } else { f32::INFINITY });
    let relief = Relief { depth: 0.1, level: 0.25 };

    let raised = base.with_height_on_device(&height, true, relief, [1.0; 2], 0).unwrap();
    let on_device = raised.on_device.as_ref().unwrap();
    let vertices: Vec<[[f32; 4]; 4]> = read(on_device, &on_device.vertices);
    let host = Arc::new(raised).on_host().unwrap();

    assert!(host.mesh.positions == base.mesh.positions);
    assert!(vertices.iter().zip(&host.mesh.positions).all(|(row, position)| Vec4::from(row[0]).truncate() == *position));
}

fn check_large_constant_height(value: f32) {
    let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(device) = compute_device() else { return };

    // Sample fractional coordinates throughout a single texel interval
    const FRACTIONS: usize = 100;
    let mut mesh = materialcraft_geom::primitives::plane(1.0, FRACTIONS - 1);
    for (index, uv) in mesh.uvs.iter_mut().enumerate() {
        let u = (0.5 + (index % FRACTIONS) as f32 / FRACTIONS as f32) * 0.5;
        let v = (0.5 + (index / FRACTIONS) as f32 / FRACTIONS as f32) * 0.5;
        *uv = materialcraft_geom::glam::Vec2::new(u, v);
    }
    let base = Arc::new(Scene::new(mesh));
    let height = resident_height(&device, [2, 2], |_, _| value);

    // Keep the displacement itself small enough for meaningful finite geometry
    let relief = Relief { depth: 1e-36, level: 0.0 };

    let raised = base.with_height_on_device(&height, true, relief, [1.0; 2], 0).unwrap();
    let on_device = raised.on_device.as_ref().unwrap();
    let vertices: Vec<[[f32; 4]; 4]> = read(on_device, &on_device.vertices);
    let host = Arc::new(raised).on_host().unwrap();

    assert_eq!(vertices.len(), host.mesh.positions.len());
    for (index, (row, position)) in vertices.iter().zip(&host.mesh.positions).enumerate() {
        let device_position = Vec4::from(row[0]).truncate();
        assert!(device_position.is_finite(), "nonfinite vertex {index} at {:?}", base.mesh.uvs[index]);
        assert!((device_position - *position).abs().max_element() <= 1e-4, "vertex {index}: {device_position} differs from {position}");
    }
}

#[test]
fn fractional_positive_maximum_height_stays_finite() {
    check_large_constant_height(f32::MAX);
}

#[test]
fn fractional_negative_maximum_height_stays_finite() {
    check_large_constant_height(-f32::MAX);
}

/// Two height edits raised on the device after the first draw without uploading geometry or the
/// relief's topology and read back only the raised bounds; the frames match frames of the host copies
#[test]
fn a_height_edit_on_the_device_uploads_no_geometry_and_reads_back_only_the_bounds() {
    let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(device) = compute_device() else { return };

    let mut gpu = GpuViewport::new(&device.device, &device.queue, device.health.clone());
    let base = Arc::new(Scene::builtin("sphere"));
    let light = Arc::new(Lighting::new("studio"));
    let settings = Settings::default();
    let relief = Relief { depth: 0.07, level: 0.5 };
    let budget = relief_triangles(&View3d::default());

    // The first edit uploads the relief's topology once
    let before_first = geometry::UPLOADED.with(std::cell::Cell::get);
    let first = base.with_height_on_device(&resident(&device, [1024, 1024], 0), false, relief, [1.0; 2], budget).unwrap();
    gpu.render(&Arc::new(first), [None; CHANNELS], &light, &settings, [64, 64]).unwrap();
    assert!(geometry::UPLOADED.with(std::cell::Cell::get) > before_first, "the first edit's topology upload was not counted");

    for seed in [5, 11] {
        let (uploaded, read_back) = (geometry::UPLOADED.with(std::cell::Cell::get), READ_BACK.with(std::cell::Cell::get));
        let raised = Arc::new(base.with_height_on_device(&resident(&device, [1024, 1024], seed), false, relief, [1.0; 2], budget).unwrap());
        let frame = gpu.render(&raised, [None; CHANNELS], &light, &settings, [64, 64]).unwrap().read_rgba8().unwrap();

        assert_eq!(geometry::UPLOADED.with(std::cell::Cell::get) - uploaded, 0, "the height edit uploaded geometry or topology");
        assert_eq!(READ_BACK.with(std::cell::Cell::get) - read_back, BOUNDS_BYTES, "the height edit read back more than the bounds");

        let host = gpu.render(&raised.on_host().unwrap(), [None; CHANNELS], &light, &settings, [64, 64]).unwrap().read_rgba8().unwrap();
        let apart = frame.iter().zip(&host).filter(|(device, host)| device.abs_diff(**host) > 2).count();
        assert!(apart * 100 <= frame.len(), "{apart} of {} channel values differ from the host copy's frame", frame.len());
    }
}

#[test]
fn a_snapshot_of_an_old_relief_does_not_replace_the_topology_cache() {
    let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(device) = compute_device() else { return };
    let relief = Relief { depth: 0.07, level: 0.5 };

    for id in ["cube", "torus"] {
        let base = Arc::new(Scene::builtin(id));
        let budget = base.mesh.triangle_count() * 4;
        let first = Arc::new(base.with_height_on_device(&resident(&device, [64, 64], 0), true, relief, [1.0; 2], 0).unwrap());
        let current = Arc::new(base.with_height_on_device(&resident(&device, [64, 64], 5), true, relief, [1.0; 2], budget).unwrap());
        let uploaded = geometry::UPLOADED.with(std::cell::Cell::get);

        let first_host = first.on_host().unwrap();
        let next = base.with_height_on_device(&resident(&device, [64, 64], 11), true, relief, [1.0; 2], budget).unwrap();

        assert_eq!(first_host.mesh.triangle_count(), first.mesh.triangle_count());
        assert_eq!(next.mesh.triangle_count(), current.mesh.triangle_count());
        let additional = geometry::UPLOADED.with(std::cell::Cell::get) - uploaded;
        eprintln!("{id}: topology upload after reconstructing the old snapshot: {additional} bytes");
        assert_eq!(additional, 0, "the old snapshot evicted the current topology");
    }
}

#[test]
fn a_displayed_relief_snapshot_does_not_restore_the_released_cache() {
    let _adapter_test = crate::NATIVE_ADAPTER_TEST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(device) = compute_device() else { return };
    let relief = Relief { depth: 0.07, level: 0.5 };
    let allocations = || {
        device.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: Some(crate::gpu_wait::COOK_WAIT) }).unwrap();
        device.device.generate_allocator_report().map(|report| {
            let mut live: Vec<_> = report
                .allocations
                .into_iter()
                .filter(|allocation| {
                    allocation.name.starts_with("Relief ")
                        || allocation.name.starts_with("Raised relief ")
                        || allocation.name == "Viewport triangles"
                        || allocation.name == "Material thumbnail pixels"
                })
                .map(|allocation| (allocation.name, allocation.size))
                .collect();
            live.sort();
            live
        })
    };

    for id in ["cube", "torus"] {
        let floor = allocations();
        let base = Arc::new(Scene::builtin(id));
        let base_owner = Arc::downgrade(&base);
        let budget = base.mesh.triangle_count() * 4;
        let first = Arc::new(base.with_height_on_device(&resident(&device, [64, 64], 0), true, relief, [1.0; 2], budget).unwrap());
        let next = Arc::new(base.with_height_on_device(&resident(&device, [64, 64], 5), true, relief, [1.0; 2], budget).unwrap());
        let live = allocations();
        drop(first);
        base.release_relief();
        let after_release = allocations();
        assert!(!base.keeps_relief());

        // A displayed relief can outlive the cached subdivision after the relief is switched off
        let host = next.on_host().unwrap();
        assert_eq!(host.mesh.triangle_count(), next.mesh.triangle_count());
        assert!(!base.keeps_relief(), "the displayed snapshot restored the released cache");
        drop(base);
        assert!(base_owner.upgrade().is_some(), "the device relief lost its snapshot recipe");
        drop((next, host));
        assert!(base_owner.upgrade().is_none(), "the old base scene is still retained");
        let after_drop = allocations();
        if let (Some(floor), Some(after_drop)) = (&floor, &after_drop) {
            assert_eq!(floor, after_drop, "relief buffers remained after dropping all scenes");
        }
        eprintln!("{id}: initial {floor:?}, two height results {live:?}, after cache release {after_release:?}, after drop {after_drop:?}");
    }
}

/// The inner nodes come deepest first and every child of a level's node lies in a level fitted before it
#[test]
fn inner_levels_fit_every_child_before_its_parent() {
    let base = Scene::builtin("sphere");
    let nodes = geometry::node_rows(&base.bvh);
    let levels = inner_levels(&nodes);

    let mut fitted = vec![false; nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        fitted[index] = node[2][0] < node[2][1];
    }
    for level in &levels {
        for &node in level {
            let first = node as usize + 1;
            let second = nodes[first][2][2] as usize;
            assert!(fitted[first] && fitted[second], "node {node} is fitted before its children");
        }
        for &node in level {
            fitted[node as usize] = true;
        }
    }
    assert!(fitted.iter().all(|&done| done), "a node was left out");
    assert!(levels.len() > 1);
}
