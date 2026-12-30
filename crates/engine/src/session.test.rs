use craft_texture::{Image, Kind, resource_key};
use materialcraft_core::{Package, Resource};
use materialcraft_formats::{Depth, encode};

use crate::session::Session;

fn normal_map_session() -> Session {
    let mut pkg = Package::new("T");
    let png = encode(&Image::filled(4, 4, Kind::Color, [0.5, 0.5, 1.0, 1.0]), "png", Depth::U8, false).unwrap();
    pkg.resources.push(Resource::new("n", "n.png", materialcraft_core::ResourceBytes::new(png)));
    Session::new(pkg)
}

#[test]
fn the_resource_decoder_reads_data_maps_as_stored() {
    let s = normal_map_session();
    let dec = s.resource_decoder();
    let color = dec(&resource_key("n", false)).unwrap();
    let data = dec(&resource_key("n", true)).unwrap();
    // 8-bit color is sRGB-decoded (0.5 -> ~0.214); a data map keeps 0.5.
    assert!((color.get(0, 0, false)[0] - 0.214).abs() < 0.01);
    assert!((data.get(0, 0, false)[0] - 0.5).abs() < 0.01);
    assert!((data.get(0, 0, false)[2] - 1.0).abs() < 0.01);
}

#[test]
fn an_older_decoder_can_finish_without_retaining_a_removed_bitmap() {
    let mut session = normal_map_session();
    let previous = session.resource_decoder();
    let export = session.export_snapshot();
    let name = resource_key("n", true);
    let first = previous(&name).unwrap();
    let first_plane = std::sync::Arc::downgrade(first.shared_data());
    drop(first);

    session.pkg.resources.clear();
    let current = session.resource_decoder();
    assert!(current(&name).is_none());
    assert!(first_plane.upgrade().is_none());

    for decode in [previous, export().resource_decoder()] {
        let finished = decode(&name).unwrap();
        assert!((finished.get(0, 0, false)[2] - 1.0).abs() < 0.01);
        let late_plane = std::sync::Arc::downgrade(finished.shared_data());
        drop(finished);
        assert!(late_plane.upgrade().is_none(), "the active document retained a removed bitmap from an older cook");
    }
}

#[test]
fn concurrent_workers_share_one_decoded_plane_for_the_same_resource() {
    let mut session = normal_map_session();
    let image = Image::gray(512, 512, |x, y| (x ^ y) as f32 / 512.0);
    let png = materialcraft_formats::encode(&image, "png", Depth::U16, false).unwrap();
    session.pkg.resources[0].bytes = materialcraft_core::ResourceBytes::new(png);
    let start = std::sync::Barrier::new(8);
    let decoded = std::thread::scope(|scope| {
        let tasks: Vec<_> = (0..8)
            .map(|index| {
                let decode = if index % 2 == 0 { session.export_snapshot()().resource_decoder() } else { session.resource_decoder() };
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    decode(&resource_key("n", true)).unwrap()
                })
            })
            .collect();
        tasks.into_iter().map(|task| task.join().unwrap()).collect::<Vec<_>>()
    });

    assert!(decoded.iter().all(|plane| std::sync::Arc::ptr_eq(plane.shared_data(), decoded[0].shared_data())));
}

#[test]
#[ignore = "release measurement of cold and cached session bitmap decoding"]
fn measure_cold_and_cached_bitmap_decode() {
    use std::{sync::Arc, time::Instant};
    let source = Image::gray(2048, 2048, |x, y| f32::from(((x * 31) ^ (y * 719)) as u16) / 65535.0);
    let png = encode(&source, "png", Depth::U16, false).unwrap();
    let encoded_bytes = png.len();
    let mut package = Package::new("Bitmap decode timing");
    package.resources.push(Resource::new("height", "height.png", materialcraft_core::ResourceBytes::new(png)));
    let key = resource_key("height", true);
    for _ in 0..7 {
        let session = Session::with_library(package.clone(), Arc::default());
        let decoder = session.resource_decoder();
        let start = Instant::now();
        let cold = decoder(&key).unwrap();
        let cold_us = start.elapsed().as_micros();
        let start = Instant::now();
        let warm = decoder(&key).unwrap();
        let warm_ns = start.elapsed().as_nanos();
        assert_eq!((cold.width(), cold.height(), cold.kind()), (source.width(), source.height(), source.kind()));
        let stored = |v: f32| (v * 65535.0).round() as u16;
        assert!(cold.data().iter().zip(source.data()).all(|(&actual, &expected)| stored(actual) == stored(expected)));
        assert!(Arc::ptr_eq(cold.shared_data(), warm.shared_data()));
        println!("bitmap-decode bytes={encoded_bytes} cold-us={cold_us} warm-ns={warm_ns}");
    }
}

fn stamp_package() -> (Package, materialcraft_core::NodeId, [materialcraft_core::NodeId; 2]) {
    use materialcraft_core::{Graph, OutputFormat, PatternGraph, PatternNodeKind, ResourceBytes, SizeMode, Value};

    let image = Image::gray(128, 128, |x, y| ((13 * x + 7 * y + 3 * x * y) % 253) as f32 / 255.0);
    let bytes = ResourceBytes::new(encode(&image, "png", Depth::U8, false).unwrap());
    let mut package = Package::new("Stamp sampling");
    for name in ["Field", "Copy"] {
        package.resources.push(Resource::new(name, format!("{name}.png"), bytes.clone()));
    }
    let mut graph = Graph::new("Shared image");
    graph.size = [5; 2];
    graph.format = OutputFormat::F32;
    let input = graph.add_node("input_grayscale", [0.0; 2]);
    let base = &mut graph.node_mut(input).unwrap().base;
    base.size_mode = SizeMode::Absolute;
    base.size = [5; 2];
    base.format = OutputFormat::U8;
    graph.input_images.insert("input".into(), "Field".into());
    graph.input_images_linear.insert("input".into());
    let stamps = [0.0, 80.0].map(|y| {
        let id = graph.add_node("fx_map", [100.0, y]);
        let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
        pattern.nodes[0].parameters.insert("patterntype".into(), Value::Int(1));
        pattern.nodes[0].parameters.insert("patternsize".into(), Value::Float2([0.5; 2]));
        let node = graph.node_mut(id).unwrap();
        node.base.format = OutputFormat::F32;
        node.params.insert("color_mode".into(), Value::Bool(false));
        node.params.insert("roughness".into(), Value::Float(0.0));
        node.params.insert("pattern".into(), Value::PatternGraph(Box::new(pattern)));
        graph.connect(input, "output", id, "pattern0").unwrap();
        id
    });
    package.graphs.push(graph);
    (package, input, stamps)
}

#[test]
fn preview_stamps_reuse_sampling_levels_independently() {
    let (package, _, stamps) = stamp_package();
    let mut session = Session::new(package);
    let base = 0x3f01_4181;
    let mip = 0x3f01_8182;
    let pixels = |cook: &materialcraft_eval::Cooked| {
        stamps.map(|id| {
            assert_eq!(cook.nodes[&id].error, None);
            cook.image(id, 0).unwrap().get_gray(9, 8, false).to_bits()
        })
    };
    assert_eq!(pixels(session.cook()), [base; 2]);
    let change_precision = |session: &mut Session| {
        for format in ["u16", "f32"] {
            crate::execute(session, "graph.node.base", &serde_json::json!({"id":stamps[0].0,"format":format})).unwrap();
            session.cook();
        }
    };
    change_precision(&mut session);
    assert_eq!(pixels(session.cook()), [mip, base], "only the edited stamp reacquires its input levels");
    crate::execute(&mut session, "graph.size", &serde_json::json!({"width":32})).unwrap();
    assert_eq!(pixels(session.cook()), [mip, base]);
    assert_eq!(pixels(&session.cook_full(0)), [base; 2]);
    for extent in [64, 32] {
        crate::execute(&mut session, "graph.size", &serde_json::json!({"width":extent})).unwrap();
    }
    assert_eq!(pixels(session.cook()), [base; 2]);
    change_precision(&mut session);
    assert_eq!(pixels(session.cook()), [mip, base]);
    crate::execute(&mut session, "graph.input.bind", &serde_json::json!({"identifier":"input","resource":"Copy","linear":true})).unwrap();
    assert_eq!(pixels(session.cook()), [base; 2]);
}

#[test]
fn a_bake_reuses_an_unchanged_preview_instance() {
    use materialcraft_core::{Graph, Value};

    let mut solid = Graph::new("Solid");
    let fill = solid.add_node("uniform", [0.0; 2]);
    let out = solid.add_node("output", [100.0, 0.0]);
    solid.connect(fill, "output", out, "input").unwrap();
    let mut parent = Graph::new("Solid material");
    parent.size = [4; 2];
    let instance = parent.add_node("graph_instance", [0.0; 2]);
    parent.node_mut(instance).unwrap().params.insert("graph".into(), Value::Text(solid.name.clone()));
    let output = parent.add_node("output", [100.0, 0.0]);
    parent.connect(instance, "output", output, "input").unwrap();
    let mut package = Package::new("Instance export");
    package.graphs.extend([parent, solid]);
    let mut session = Session::new(package);
    session.cook();

    let bake = crate::MaterialOptions::default().cook_outputs(&session, &crate::ExportRequest::new(0)).unwrap();

    assert!(bake.nodes[&instance].cached);
    assert_eq!(bake.image(output, 0).unwrap().data(), session.cook_full(0).image(output, 0).unwrap().data());
}

#[test]
fn a_bake_acquires_stamp_inputs_afresh_after_an_editor_precision_change() {
    let (mut package, _, stamps) = stamp_package();
    let graph = &mut package.graphs[0];
    let output = graph.add_node("output", [200.0, 0.0]);
    graph.connect(stamps[0], "output", output, "input").unwrap();
    let mut session = Session::new(package);
    session.cook();
    for format in ["u16", "f32"] {
        crate::execute(&mut session, "graph.node.base", &serde_json::json!({"id":stamps[0].0,"format":format})).unwrap();
        session.cook();
    }
    let oracle = session.cook_full(0);
    let fresh = oracle.image(output, 0).unwrap().data();

    let bake = crate::MaterialOptions::default().cook_outputs(&session, &crate::ExportRequest::new(0)).unwrap();

    assert_ne!(session.cooked.image(output, 0).unwrap().data(), fresh);
    assert_eq!(bake.image(output, 0).unwrap().data(), fresh);
}

#[test]
fn changing_one_instances_precision_updates_its_fixed_precision_stamp() {
    use materialcraft_core::{Graph, OutputFormat, Value};

    let (mut package, source, stamps) = stamp_package();
    let child = &mut package.graphs[0];
    let out = child.add_node("output", [200.0, 0.0]);
    child.connect(stamps[0], "output", out, "input").unwrap();
    let mut parent = Graph::new("Paired instances");
    parent.size = [5; 2];
    parent.format = OutputFormat::F32;
    parent.input_images = std::mem::take(&mut child.input_images);
    parent.input_images_linear = std::mem::take(&mut child.input_images_linear);
    let input = parent.add_node("input_grayscale", [0.0; 2]);
    parent.node_mut(input).unwrap().base = child.node(source).unwrap().base.clone();
    let instances = [0.0, 80.0].map(|y| {
        let instance = parent.add_node("graph_instance", [100.0, y]);
        let node = parent.node_mut(instance).unwrap();
        node.params.insert("graph".into(), Value::Text(child.name.clone()));
        node.base.format = OutputFormat::F32;
        parent.connect(input, "output", instance, "input").unwrap();
        instance
    });
    package.graphs.insert(0, parent);
    let mut session = Session::new(package);
    let pixels = |cooked: &materialcraft_eval::Cooked| {
        instances.map(|id| {
            assert_eq!(cooked.nodes[&id].error, None);
            cooked.image(id, 0).unwrap().get_gray(9, 8, false).to_bits()
        })
    };
    assert_eq!(pixels(session.cook()), [0x3f01_4181; 2]);
    for format in ["u16", "f32"] {
        crate::execute(&mut session, "graph.node.base", &serde_json::json!({"id":instances[0].0,"format":format})).unwrap();
        assert_eq!(pixels(session.cook()), [0x3f01_8182, 0x3f01_4181]);
    }
    assert_eq!(pixels(&session.cook_full(0)), [0x3f01_4181; 2]);
}

#[test]
fn bitmap_nodes_read_default_colors_from_the_file_and_keep_explicit_data_reads() {
    use materialcraft_core::{Graph, OutputFormat, ResourceBytes, Value};

    let field = Image::filled(16, 16, Kind::Color, [64.0, 128.0, 192.0, 97.0].map(|v| v / 255.0));
    let png = encode(&field, "png", Depth::U8, false).unwrap();
    for (gamma_chunk, expected) in [(false, [64, 128, 192, 97]), (true, [136, 186, 224, 97])] {
        let mut bytes = png.clone();
        if gamma_chunk {
            // Insert a unit gAMA chunk, including its CRC, immediately after IHDR.
            bytes.splice(33..33, *b"\0\0\0\x04gAMA\0\x01\x86\xa0\x31\xe8\x96\x5f");
        }
        let mut package = Package::new("Bitmap file colors");
        package.resources.push(Resource::new("field", "field.png", ResourceBytes::new(bytes)));
        let mut graph = Graph::new("File and data reads");
        graph.size = [4, 4];
        graph.format = OutputFormat::U8;
        let bitmap = graph.add_node("bitmap", [0.0; 2]);
        let data = graph.add_node("bitmap", [0.0, 80.0]);
        let input = graph.add_node("input_color", [0.0, 160.0]);
        graph.input_images.insert("input".into(), "field".into());
        graph.input_images_from_file.insert("input".into());
        for id in [bitmap, data] {
            graph.node_mut(id).unwrap().params.insert("resource".into(), Value::Text("field".into()));
        }
        graph.node_mut(data).unwrap().params.insert("colour_space".into(), Value::Enum(1));
        package.graphs.push(graph);
        let mut session = Session::new(package);
        let cook = session.cook();
        let pixel = |id| cook.image(id, 0).unwrap().get(0, 0, false).map(|v| (v * 255.0).round() as u8);
        assert_eq!(pixel(bitmap), expected);
        assert_eq!(pixel(data), [64, 128, 192, 97]);
        assert_eq!(pixel(input), expected);
        for (linear, levels) in [(Some(true), [64, 128, 192, 97]), (None, expected), (Some(false), [13, 55, 134, 97]), (None, expected)] {
            let mut params = serde_json::json!({"identifier": "input", "resource": "field"});
            if let Some(value) = linear {
                params["linear"] = value.into();
            }
            crate::execute(&mut session, "graph.input.bind", &params).unwrap();
            assert_eq!(session.graph().unwrap().input_images_from_file.contains("input"), linear.is_none());
            let rebound = session.cook().image(input, 0).unwrap().get(0, 0, false).map(|v| (v * 255.0).round() as u8);
            assert_eq!(rebound, levels);
        }
    }
}

#[cfg(test)]
mod merge_tests {
    use crate::Session;

    fn set(s: &mut Session, key: &str) {
        s.edit_merged(key, "Set parameter", |s| {
            s.modified = true;
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn same_key_merges_until_finish_edit() {
        let mut s = crate::new_session();
        let base = s.history().len();
        set(&mut s, "k");
        set(&mut s, "k");
        assert_eq!(s.history().len(), base + 1, "one drag is one entry");
        s.finish_edit();
        set(&mut s, "k");
        assert_eq!(s.history().len(), base + 2, "a second drag after finish_edit is a new entry");
    }
}

#[test]
fn failed_package_edits_restore_the_header_in_active_and_inactive_documents() {
    let mut session = crate::sample_session();
    let original = session.document_id;
    session.pkg.format_version = Some("0.1.3".into());
    for inactive in [false, true] {
        if inactive {
            session.open_package(Package::new("Other"), None).unwrap();
            assert_ne!(session.document_id, original);
        }
        let result: crate::Result<()> = session.edit_package(original, "Failed edit", None, |pkg| {
            pkg.format_version = None;
            Err(crate::EngineError::Other("failed".into()))
        });

        assert!(result.is_err());
        assert_eq!(session.package(original).unwrap().format_version.as_deref(), Some("0.1.3"));
    }
}

#[test]
fn failed_merged_edits_restore_clean_flags_and_history() {
    let mut s = crate::sample_session();
    s.edit_merged("k", "Set", |_| Ok(())).unwrap();
    s.modified = false;
    s.dirty = false;
    let name = s.pkg.name.clone();
    let history = s.history();
    let result: crate::Result<()> = s.edit_merged("k", "Set", |s| {
        s.pkg.name = "partial".into();
        s.changed();
        Err(crate::EngineError::Other("failed".into()))
    });
    assert!(result.is_err());
    assert_eq!(s.pkg.name, name);
    assert_eq!(s.history(), history);
    assert!(!s.modified && !s.dirty);
}

#[cfg(test)]
mod group_tests {
    use crate::{EngineError, Session, execute};
    use serde_json::json;

    fn two_nodes() -> (Session, u64, u64) {
        let mut s = crate::sample_session();
        execute(&mut s, "file.new", &json!({"template": "empty"})).unwrap();
        let a = execute(&mut s, "graph.node.add", &json!({"def": "uniform"})).unwrap()["id"].as_u64().unwrap();
        let b = execute(&mut s, "graph.node.add", &json!({"def": "levels"})).unwrap()["id"].as_u64().unwrap();
        (s, a, b)
    }

    #[test]
    fn a_group_is_one_undo_entry_and_one_undo_reverts_all() {
        let (mut s, a, b) = two_nodes();
        let base = s.history().len();
        s.group("Rewire", |s| {
            execute(s, "graph.connect", &json!({"from": a, "to": b, "toPort": "input"}))?;
            execute(s, "graph.disconnect", &json!({"to": b, "toPort": "input"}))?;
            execute(s, "graph.connect", &json!({"from": a, "to": b, "toPort": "input"}))?;
            Ok(())
        })
        .unwrap();
        assert_eq!(s.history().len(), base + 1);
        assert_eq!(s.history().last().map(String::as_str), Some("Rewire"));
        assert_eq!(s.undo().as_deref(), Some("Rewire"));
        assert!(s.graph().unwrap().connections.is_empty(), "the single undo removed every step");
    }

    #[test]
    fn a_failing_group_restores_everything_and_records_nothing() {
        let (mut s, a, b) = two_nodes();
        let base = s.history().len();
        s.pkg.format_version = Some("0.1.3".into());
        let r: Result<(), EngineError> = s.group("Rewire", |s| {
            execute(s, "graph.connect", &json!({"from": a, "to": b, "toPort": "input"}))?;
            s.pkg.format_version = None;
            Err(EngineError::Other("boom".into()))
        });

        assert!(r.is_err());
        assert_eq!(s.pkg.format_version.as_deref(), Some("0.1.3"));
        assert_eq!(s.history().len(), base);
        assert!(s.graph().unwrap().connections.is_empty());
    }

    #[test]
    fn begin_and_end_group_span_several_calls_and_an_untouched_group_records_nothing() {
        let (mut s, a, b) = two_nodes();
        let base = s.history().len();
        s.begin_group("Nothing");
        s.end_group();
        assert_eq!(s.history().len(), base);
        s.begin_group("Both");
        execute(&mut s, "graph.connect", &json!({"from": a, "to": b, "toPort": "input"})).unwrap();
        execute(&mut s, "graph.node.param", &json!({"id": b, "param": "in_low", "value": [0.2, 0.2, 0.2, 0.2]})).unwrap();
        s.end_group();
        assert_eq!(s.history().len(), base + 1);
    }
}

#[test]
fn a_group_with_only_failed_edits_preserves_redo_and_clean_flags() {
    let mut s = crate::sample_session();
    s.edit("Prior", |s| {
        s.pkg.name = "Prior".into();
        Ok(())
    })
    .unwrap();
    s.undo();
    assert!(s.can_redo());
    s.modified = false;
    s.dirty = false;
    let history = s.history();
    let name = s.pkg.name.clone();
    s.begin_group("Rejected");
    let result: crate::Result<()> = s.edit("Bad", |s| {
        s.pkg.name = "Partial".into();
        Err(crate::EngineError::Other("failed".into()))
    });
    assert!(result.is_err());
    s.end_group();
    assert_eq!(s.pkg.name, name);
    assert_eq!(s.history(), history);
    assert!(s.can_redo());
    assert!(!s.modified && !s.dirty);
}

#[test]
fn a_caught_nested_group_error_rolls_back_only_its_own_edits() {
    let mut s = crate::sample_session();
    let original = s.pkg.name.clone();
    let count = s.history().len();
    s.group("Outer", |s| {
        s.edit("Outer edit", |s| {
            s.pkg.name = "Outer".into();
            Ok(())
        })?;
        let result: crate::Result<()> = s.group("Inner", |s| {
            s.edit("Inner edit", |s| {
                s.pkg.name = "Partial inner".into();
                Ok(())
            })?;
            Err(crate::EngineError::Other("failed".into()))
        });
        assert!(result.is_err());
        assert_eq!(s.pkg.name, "Outer");
        Ok(())
    })
    .unwrap();
    assert_eq!(s.history().len(), count + 1);
    s.undo();
    assert_eq!(s.pkg.name, original);
}

#[test]
fn a_failed_group_recooks_if_it_cooked_a_temporary_document() {
    use crate::{core::NodeId, execute};
    use serde_json::json;
    let mut s = crate::new_session();
    s.graph_mut().unwrap().size = [4; 2];
    let id = NodeId(execute(&mut s, "graph.node.add", &json!({"def": "uniform"})).unwrap()["id"].as_u64().unwrap());
    execute(&mut s, "graph.node.param", &json!({"id": id.0, "param": "color_mode", "value": true})).unwrap();
    let before = s.cook().image(id, 0).unwrap().data().to_vec();
    let result: crate::Result<()> = s.group("Temporary", |s| {
        execute(s, "graph.node.param", &json!({"id": id.0, "param": "color", "value": [0.1, 0.8, 0.2, 1.0]}))?;
        s.cook();
        Err(crate::EngineError::Other("failed".into()))
    });

    assert!(result.is_err());

    s.cook_if_dirty();

    assert_eq!(s.cooked.image(id, 0).unwrap().data(), before.as_slice());
}

/// Guards the properties' unsaved marks: the saved package is the opened one until a save, keeps the values from
/// before an edit while the document is modified, and becomes the open package again after a save.
#[test]
fn the_saved_package_is_the_one_before_the_unsaved_edits() {
    let mut s = crate::new_session();
    let id = crate::execute(&mut s, "graph.node.add", &serde_json::json!({"def": "blur"})).unwrap()["id"].as_u64().unwrap();
    s.modified = false;
    let intensity = |pkg: &Package| pkg.graphs[0].node(materialcraft_core::NodeId(id)).unwrap().params.get("intensity").cloned();
    let saved = intensity(s.saved_package().unwrap());
    crate::execute(&mut s, "graph.node.param", &serde_json::json!({"id": id, "param": "intensity", "value": 7.0})).unwrap();
    assert!(s.modified);
    assert_eq!(intensity(s.saved_package().unwrap()), saved, "the saved package keeps the value from before the edit");
    assert_ne!(intensity(&s.pkg), saved);
    s.modified = false;
    assert_eq!(intensity(s.saved_package().unwrap()), intensity(&s.pkg), "after a save the open package is the saved one");
}

/// A cancelled drag takes back everything it did (review on #347): dragging the seed clears the seed function, which
/// setting the old number back cannot restore.
#[test]
fn cancel_edit_rolls_back_a_gesture_with_its_modified_flag() {
    let mut s = crate::new_session();
    s.pkg.graphs[0].seed = 3;
    s.pkg.graphs[0].seed_function = Some(materialcraft_core::FunctionGraph::default());
    s.modified = false;
    s.finish_edit();
    let history = s.history();
    for seed in [5, 9] {
        crate::execute(&mut s, "graph.seed", &serde_json::json!({"seed": seed})).unwrap();
    }
    assert!(s.pkg.graphs[0].seed_function.is_none() && s.modified);

    assert!(s.cancel_edit());
    assert_eq!(s.pkg.graphs[0].seed, 3);
    assert!(s.pkg.graphs[0].seed_function.is_some(), "the seed function comes back");
    assert!(!s.modified);
    assert_eq!(s.history(), history, "a cancelled gesture leaves no undo step");
    assert!(!s.cancel_edit(), "nothing is left to cancel");
}

#[path = "session/retired_plane.rs"]
mod retired_plane;

#[test]
fn seed_edit_releases_superseded_device_planes_but_keeps_both_previews() {
    use materialcraft_core::{MaterialChannel, OutputFormat};
    use materialcraft_eval::NodeOutput;
    use materialcraft_nodes::atomic::MaterialImage;
    use std::sync::Arc;

    let mut session = crate::new_session();
    let graph = &mut session.pkg.graphs[0];
    graph.size = [4; 2];
    let [intermediate, pinned, material] = std::array::from_fn(|_| graph.add_node("uniform", [0.0; 2]));
    session.cook();
    session.view2d.node = Some(pinned);
    session.material_preview.channels.insert(MaterialChannel::Height, crate::MaterialSource { graph: 0, node: material, port: "output".into() });
    let [old, image, channel] = [intermediate, pinned, material].map(|id| {
        let device = Arc::new(MaterialImage::new([1; 2], Kind::Gray, OutputFormat::F32, Arc::new(retired_plane::RetiredPlane), || None));
        let weak = Arc::downgrade(&device);
        session.cooked.nodes.get_mut(&id).unwrap().outputs = Arc::new(vec![NodeOutput::Device(device)]);
        weak
    });

    let footprint = crate::inspect::preview_device_images(&session);
    let alias = session.cooked.nodes[&material].clone();
    session.material_cooked.entry(1).or_default().nodes.insert(material, alias);
    assert_eq!(crate::inspect::preview_device_images(&session), footprint);
    session.material_cooked.clear();
    crate::execute(&mut session, "graph.seed", &serde_json::json!({"seed": 18})).unwrap();
    let remaining = crate::inspect::preview_device_images(&session);
    assert!(remaining.0 < footprint.0 && remaining.1 < footprint.1);
    assert!(old.upgrade().is_none());
    assert!(image.upgrade().is_some() && channel.upgrade().is_some());
    session.cook();
    assert!(image.upgrade().is_none() && channel.upgrade().is_none());
    assert!(session.cooked.image(intermediate, 0).is_some());
}

#[test]
fn changing_a_linked_source_and_rewiring_invalidate_the_published_plan() {
    use materialcraft_core::{Graph, GraphInstance, GraphPort, Value};
    use std::sync::Arc;
    let mut library = Package::new("Library");
    let mut source = Graph::new("Source");
    let fill = source.add_node("uniform", [0.0; 2]);
    source.node_mut(fill).unwrap().params.insert("color".into(), Value::Color([0.3; 4]));
    let out = source.add_node("output", [0.0; 2]);
    source.node_mut(out).unwrap().params.insert("identifier".into(), Value::Text("field".into()));
    source.connect(fill, "output", out, "input").unwrap();
    library.graphs.push(source);
    let mut root = Graph::new("Caller");
    root.size = [5; 2];
    let call = root.add_node("graph_instance", [0.0; 2]);
    root.node_mut(call).unwrap().instance = Some(GraphInstance {
        graph: "Source".into(),
        package: "library".into(),
        outputs: vec![GraphPort { identifier: "field".into(), type_code: 1 }],
        label: String::new(),
        inputs: vec![],
        defaults: Default::default(),
    });
    let other = root.add_node("uniform", [0.0; 2]);
    let target = root.add_node("output", [0.0; 2]);
    root.connect(call, "field", target, "input").unwrap();
    let mut pkg = Package::new("Document");
    pkg.dependencies.insert("library".into(), Arc::new(library));
    pkg.graphs.push(root);
    let mut session = Session::new(pkg);

    // Only the published preview can still own a complete result
    session.cache.lock().unwrap().set_limit(1);
    let initial = session.cook().image(target, 0).unwrap().clone();
    session.pkg.graphs[0].node_mut(other).unwrap().params.insert("color".into(), Value::Color([0.9; 4]));
    let edited = session.cook();

    assert!(edited.nodes[&call].cached && edited.nodes[&target].cached && !edited.nodes[&other].cached);

    let next = Arc::make_mut(session.pkg.dependencies.get_mut("library").unwrap());
    next.graphs[0].node_mut(fill).unwrap().params.insert("color".into(), Value::Color([0.5; 4]));
    let rebuilt = session.cook().image(target, 0).unwrap().clone();

    assert_ne!(rebuilt, initial);

    let edge = &mut session.pkg.graphs[0].connections[0];
    edge.from = other;
    edge.from_port = "output".into();
    let rewired = session.cook();

    assert_eq!(rewired.image(target, 0), rewired.image(other, 0));
    assert_ne!(rewired.image(target, 0), Some(&rebuilt));

    session.cache.lock().unwrap().clear();

    assert!(!session.cook().nodes[&call].cached);

    session.cache.lock().unwrap().set_limit(0);

    assert!(!session.cook().nodes[&call].cached);
}

#[path = "session/rebuild_probe.rs"]
mod rebuild_probe;

#[test]
fn disabling_history_releases_intermediates_before_the_next_allocation() {
    use materialcraft_core::OutputFormat;
    use materialcraft_eval::NodeOutput;
    use materialcraft_nodes::atomic::MaterialImage;
    use std::sync::{Arc, atomic::Ordering};

    let mut session = crate::new_session();
    let graph = &mut session.pkg.graphs[0];
    graph.size = [4; 2];
    let [source, visible] = std::array::from_fn(|_| graph.add_node("uniform", [0.0; 2]));
    session.cook();
    session.view2d.node = Some(visible);

    let [intermediate, displayed] = [source, visible].map(|id| {
        let image = Arc::new(MaterialImage::new([1; 2], Kind::Gray, OutputFormat::F32, Arc::new(retired_plane::RetiredPlane), || None));
        let weak = Arc::downgrade(&image);
        session.cooked.nodes.get_mut(&id).unwrap().outputs = Arc::new(vec![NodeOutput::Device(image)]);
        weak
    });
    let probe = Arc::new(rebuild_probe::RebuildProbe { intermediate, displayed, released_before_rebuild: false.into() });
    session.blur_executor = Some(probe.clone());

    crate::execute(&mut session, "session.resources", &serde_json::json!({"cacheMib": 0})).unwrap();

    assert!(probe.intermediate.upgrade().is_some() && probe.displayed.upgrade().is_some());

    let cooked = session.cook();

    assert!(probe.released_before_rebuild.load(Ordering::Relaxed));
    assert!(probe.displayed.upgrade().is_none());
    assert!(cooked.image(source, 0).is_some() && cooked.image(visible, 0).is_some());
}
