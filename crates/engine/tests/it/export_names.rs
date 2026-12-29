use materialcraft_engine::{ExportRequest, Session, core::NodeId, execute, file_cmds::export_outputs, formats, new_session};
use serde_json::json;

fn session() -> (Session, Vec<u64>) {
    let mut s = new_session();
    execute(&mut s, "graph.size", &json!({"width": 16})).unwrap();
    let mut outputs = Vec::new();
    for (name, value) in [("first", 0.2), ("second", 0.8)] {
        let source =
            execute(&mut s, "graph.node.add", &json!({"def": "uniform", "params": {"color": [value, value, value, 1.0]}})).unwrap()["id"].as_u64().unwrap();
        let output =
            execute(&mut s, "graph.node.add", &json!({"def": "output", "params": {"identifier": name}, "connectFrom": {"node": source}})).unwrap()["id"]
                .as_u64()
                .unwrap();
        outputs.push(output);
    }
    (s, outputs)
}

#[test]
fn automatic_png_depth_uses_each_outputs_resolved_format_and_respects_an_override() {
    use materialcraft_engine::core::{OutputFormat, png_sample_format};
    let (mut session, outputs) = session();
    for (graph, source, expected, depth) in [("u8", "u16", OutputFormat::U16, formats::Depth::U16), ("u16", "u8", OutputFormat::U8, formats::Depth::U8)] {
        execute(&mut session, "graph.format", &json!({"format": graph})).unwrap();
        let source_id = session.graph().unwrap().connections.iter().find(|wire| wire.to == NodeId(outputs[0])).unwrap().from;
        execute(&mut session, "graph.node.base", &json!({"id": source_id, "format": source})).unwrap();
        execute(&mut session, "graph.node.param", &json!({"id": source_id, "param":"color", "value":[0.12345, 0.37891, 0.64123, 1.0]})).unwrap();
        let mut request = ExportRequest { outputs: Some(vec!["first".into()]), ..ExportRequest::new(0) };
        let auto = export_outputs(&session, &request).unwrap().remove(0);

        assert_eq!(png_sample_format(&auto.bytes), Some(expected));
        request.depth = Some(depth);
        assert_eq!(export_outputs(&session, &request).unwrap()[0].bytes, auto.bytes);
        request.depth = Some(if depth == formats::Depth::U8 { formats::Depth::U16 } else { formats::Depth::U8 });
        assert_ne!(export_outputs(&session, &request).unwrap()[0].bytes, auto.bytes);
    }
}

#[test]
fn dds_invalid_output_choices_fail_before_editing_or_writing() {
    use materialcraft_engine::core::Value;
    let (mut session, ids) = session();
    for (name, value) in [("export_format", 14), ("mipmaps", 16)] {
        let before = session.pkg.clone();
        let add = json!({"def":"output", "params":{(name):value}});
        let edit = json!({"id":ids[0], "param":name, "value":value});
        for (command, params) in [("graph.node.add", add), ("graph.node.param", edit)] {
            let error = execute(&mut session, command, &params).unwrap_err().to_string();
            assert!(error.contains(name) && error.contains(&value.to_string()), "{error}");
            assert_eq!(session.pkg, before);
        }

        // Direct model edits can bypass command validation
        let node = NodeId(ids[0]);
        session.graph_mut().unwrap().node_mut(node).unwrap().params.insert(name.into(), Value::Enum(value));
        let request = ExportRequest::from_params(&session, &json!({"format":"dds"})).unwrap();
        assert!(export_outputs(&session, &request).is_err());
        session.graph_mut().unwrap().node_mut(node).unwrap().params.remove(name);
    }
}

#[test]
fn dds_default_preserves_half_float_radiance_and_skips_unwired_outputs() {
    let (mut session, outputs) = session();
    session.graph_mut().unwrap().connections.retain(|wire| wire.to != NodeId(outputs[1]));
    let source = session.graph().unwrap().input_of(NodeId(outputs[0]), "input").unwrap().from;
    execute(&mut session, "graph.node.base", &json!({"id":source, "format":"f16"})).unwrap();
    execute(&mut session, "graph.node.param", &json!({"id":source, "param":"color", "value":[2.0,0.25,0.125,1.0]})).unwrap();
    let mut request = ExportRequest::from_params(&session, &json!({"format":"dds"})).unwrap();

    let files = export_outputs(&session, &request).unwrap();

    assert_eq!(files.len(), 1);
    let decoded = formats::decode(&files[0].bytes, true).unwrap();
    assert_eq!(decoded.data()[0], 2.0);
    request.depth = Some(formats::Depth::F32);
    let full = export_outputs(&session, &request).unwrap();
    assert!(files[0].bytes.len() < full[0].bytes.len());
    session.graph_mut().unwrap().connections.clear();
    assert!(export_outputs(&session, &request).is_err());
}

#[test]
fn export_rejects_duplicate_final_names_from_patterns_identifiers_and_sanitization() {
    for (identifiers, pattern) in [
        (["first", "second"], "same"),
        (["first", "second"], "$(usage)"),
        (["same", "same"], "$(identifier)"),
        (["Map", "map"], "$(identifier)"),
        (["map?", "map*"], "$(identifier)"),
        (["a/map", "b/map"], "$(identifier)"),
    ] {
        let (mut s, outputs) = session();
        for (&id, name) in outputs.iter().zip(identifiers) {
            execute(&mut s, "graph.node.param", &json!({"id": id, "param": "identifier", "value": name})).unwrap();
        }
        let result = export_outputs(&s, &ExportRequest { pattern: pattern.into(), ..ExportRequest::new(0) });
        assert!(result.is_err(), "colliding names were accepted: {identifiers:?}, {pattern}");
        let error = result.err().unwrap().to_string();
        assert!(error.contains("filename") && error.contains("identifier"), "{error}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct TempDir(std::path::PathBuf);

#[cfg(not(target_arch = "wasm32"))]
impl TempDir {
    fn new(name: &str) -> Self {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path = std::env::temp_dir().join(format!("mc-export-{name}-{}-{nonce}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn colliding_export_preserves_existing_files_and_writes_no_partial_outputs() {
    let (mut s, outputs) = session();
    let source = s.graph().unwrap().input_of(NodeId(outputs[0]), "input").unwrap().from;
    // The third output collides only after the first two have distinct names.
    execute(&mut s, "graph.node.add", &json!({"def": "output", "params": {"identifier": "first"}, "connectFrom": {"node": source.0}})).unwrap();
    let dir = TempDir::new("collision");
    let sentinel = b"existing file must survive a rejected export";
    std::fs::write(dir.0.join("first.png"), sentinel).unwrap();
    let result = execute(&mut s, "file.export", &json!({"dir": dir.0, "pattern": "$(identifier)"}));
    let existing = std::fs::read(dir.0.join("first.png")).unwrap();
    let files = std::fs::read_dir(&dir.0).unwrap().count();
    assert!(
        result.is_err() && existing == sentinel && files == 1,
        "colliding export modified files: response={result:?}, files={files}, sentinel preserved={}",
        existing == sentinel
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn export_rejects_existing_file_in_destination_before_writing() {
    let (mut s, _) = session();
    let dir = TempDir::new("existing");
    let sentinel = b"existing file must survive a rejected export";
    std::fs::write(dir.0.join("first.png"), sentinel).unwrap();
    let result = execute(&mut s, "file.export", &json!({"dir": dir.0, "pattern": "$(identifier)"}));
    let existing = std::fs::read(dir.0.join("first.png")).unwrap();
    let files = std::fs::read_dir(&dir.0).unwrap().count();
    assert!(
        result.is_err() && existing == sentinel && files == 1,
        "export overwrote an existing destination file: response={result:?}, files={files}, sentinel preserved={}",
        existing == sentinel
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn unique_export_writes_both_maps_with_their_expected_pixels() {
    let (mut s, outputs) = session();

    // These two PNGs are read back as sRGB colour maps
    for output in outputs {
        execute(&mut s, "graph.node.port_settings", &json!({"id":output, "usages":[{"name":"baseColor","components":"RGB"}]})).unwrap();
    }
    let dir = TempDir::new("unique");
    let result = execute(&mut s, "file.export", &json!({"dir": dir.0, "pattern": "$(identifier)"})).unwrap();

    assert_eq!(result["files"].as_array().unwrap().len(), 2);

    for (name, value) in [("first.png", 0.2), ("second.png", 0.8)] {
        let image = formats::decode(&std::fs::read(dir.0.join(name)).unwrap(), false).unwrap();

        assert_eq!((image.width(), image.height()), (16, 16));
        assert!((image.get(0, 0, false)[0] - value).abs() < 0.001, "{name}");
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn export_writes_only_the_selected_outputs_in_their_color_spaces() {
    let (mut s, _) = session();
    let dir = TempDir::new("selected");
    let stored = |name: &str| formats::decode(&std::fs::read(dir.0.join(name)).unwrap(), true).unwrap().get(0, 0, false)[0];

    let only_second = json!({"dir": dir.0, "pattern": "$(identifier)", "outputs": ["second"], "colorSpaces": {"second": "srgb"}});
    let result = execute(&mut s, "file.export", &only_second).unwrap();
    assert_eq!(result["files"].as_array().unwrap().len(), 1);
    assert!(!dir.0.join("first.png").exists(), "an unselected output stays unwritten");
    let srgb = 1.055 * 0.8_f32.powf(1.0 / 2.4) - 0.055;
    assert!((stored("second.png") - srgb).abs() < 0.005, "sRGB writes through the curve: {}", stored("second.png"));

    std::fs::remove_file(dir.0.join("second.png")).unwrap();
    execute(&mut s, "file.export", &json!({"dir": dir.0, "pattern": "$(identifier)", "colorSpaces": {"second": "linear"}})).unwrap();
    assert!((stored("second.png") - 0.8).abs() < 0.005, "linear writes the values unchanged: {}", stored("second.png"));
    assert!(dir.0.join("first.png").exists(), "without `outputs` every connected output is written");
}

#[test]
fn explicit_exports_reject_a_disconnected_map_before_emitting_any_file() {
    let (mut s, outputs) = session();
    s.graph_mut().unwrap().connections.retain(|wire| wire.to != NodeId(outputs[1]));
    for profile in [None, Some("maps"), Some("materialx")] {
        let request = json!({"outputs": ["first", "second"], "profile": profile});
        let mut emitted = Vec::new();

        let result = materialcraft_engine::material_bake::export_to(&s, &request, |_| Ok(Vec::new()), &mut |file| {
            emitted.push(file.file);
            Ok(())
        });

        let error = result.unwrap_err().to_string();
        assert!(error.contains("second") && error.contains("not connected"), "{request}: {error}");
        assert!(emitted.is_empty(), "{request}: {emitted:?}");
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn separate_selections_reject_colliding_map_names() {
    let (mut s, outputs) = session();
    for (id, name) in outputs.iter().zip(["map?", "map*"]) {
        execute(&mut s, "graph.node.param", &json!({"id": id, "param": "identifier", "value": name})).unwrap();
    }
    let dir = TempDir::new("selection");
    let sentinel = b"previous export";
    std::fs::write(dir.0.join("map_.png"), sentinel).unwrap();

    for id in ["map?", "map*"] {
        for request in [json!({"dir": dir.0, "outputs": [id], "pattern": "$(identifier)"}), json!({"dir": dir.0, "outputs": [id], "profile": "maps"})] {
            let error = execute(&mut s, "file.export", &request).unwrap_err().to_string();

            assert!(error.contains("filename") && error.contains("map?") && error.contains("map*"), "{request}: {error}");
            assert_eq!(std::fs::read(dir.0.join("map_.png")).unwrap(), sentinel);
            assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 1);
        }
    }

    // Collisions between two unselected outputs do not block an independent map
    let source = s.graph().unwrap().input_of(NodeId(outputs[0]), "input").unwrap().from;
    execute(&mut s, "graph.node.add", &json!({"def": "output", "params": {"identifier": "third"}, "connectFrom": {"node": source.0}})).unwrap();
    execute(&mut s, "file.export", &json!({"dir": dir.0, "outputs": ["third"], "pattern": "$(identifier)"})).unwrap();

    assert!(dir.0.join("third.png").is_file());
}

#[test]
fn selecting_a_map_skips_failed_or_scalar_siblings_but_not_selected_errors() {
    for def in ["input_value", "no_such_node"] {
        let (mut s, outputs) = session();
        for (&id, name) in outputs.iter().zip(["map?", "map*"]) {
            execute(&mut s, "graph.node.param", &json!({"id": id, "param": "identifier", "value": name})).unwrap();
        }
        let graph = s.graph_mut().unwrap();
        let sibling = graph.input_of(NodeId(outputs[1]), "input").unwrap().from;
        let node = graph.node_mut(sibling).unwrap();
        node.def = def.into();
        node.params.clear();
        for profile in [None, Some("maps")] {
            let export = |id: &str| materialcraft_engine::material_bake::export(&s, &json!({"profile":profile, "outputs":[id]}), |_| Ok(Vec::new()));

            let (files, report) = export("map?").unwrap();

            assert_eq!(files.len(), 1);
            assert!(files[0].file.ends_with("map_.png"), "{}", files[0].file);
            if profile.is_some() {
                assert_eq!(report["maps"][0]["identifier"], "map?");
            }
            assert!(export("map*").is_err(), "{def} cannot supply a selected image");
        }
    }
}

#[test]
fn normal_encoding_uses_the_values_after_the_y_flip() {
    let (mut s, outputs) = session();
    let id = NodeId(outputs[0]);
    let source = s.graph().unwrap().input_of(id, "input").unwrap().from;
    execute(&mut s, "graph.format", &json!({"format":"f32"})).unwrap();
    execute(&mut s, "graph.node.base", &json!({"id":source, "format":"f32"})).unwrap();
    execute(&mut s, "graph.node.param", &json!({"id":source, "param":"color", "value":[0.5, -1e-9, 1.0, 1.0]})).unwrap();
    execute(&mut s, "graph.node.port_settings", &json!({"id":id, "usages":[{"name":"normal","components":"RGB"}]})).unwrap();

    // The small negative component rounds to 1.0 after inversion in f32
    for (orientation, extension) in [("directx", ".png"), ("opengl", ".exr")] {
        let request = json!({"profile":"maps", "outputs":["first"], "normalFormat":orientation});
        let (files, _) = materialcraft_engine::material_bake::export(&s, &request, |_| Ok(Vec::new())).unwrap();

        assert!(files[0].file.ends_with(extension), "{orientation}: {}", files[0].file);
    }
}

#[test]
fn named_profiles_check_the_extension_before_emitting_any_texture() {
    let (mut s, outputs) = session();
    for (id, name, usage) in [(outputs[0], "map?", "baseColor"), (outputs[1], "map*", "roughness")] {
        execute(&mut s, "graph.node.param", &json!({"id": id, "param": "identifier", "value": name})).unwrap();
        execute(&mut s, "graph.node.port_settings", &json!({"id":id, "usages":[{"name":usage,"components":"RGB"}]})).unwrap();
    }
    for profile in ["maps", "materialx"] {
        let request = json!({"profile":profile, "outputs":["map?", "map*"]});
        let mut emitted = Vec::new();
        let result = materialcraft_engine::material_bake::export_to(&s, &request, |_| Ok(Vec::new()), &mut |file| {
            emitted.push(file.file);
            Ok(())
        });
        let error = result.unwrap_err().to_string();

        assert!(error.contains("map_.png"), "{profile}: {error}");
        assert!(emitted.is_empty(), "{profile}: {emitted:?}");
    }

    // An HDR output shares the stem, but never the PNG's filename
    execute(&mut s, "graph.format", &json!({"format": "f32"})).unwrap();
    let source = s.graph().unwrap().input_of(NodeId(outputs[1]), "input").unwrap().from;
    execute(&mut s, "graph.node.base", &json!({"id": source, "format":"f32"})).unwrap();
    execute(&mut s, "graph.node.param", &json!({"id": source, "param":"color", "value":[2.0, 0.5, 0.5, 1.0]})).unwrap();
    for profile in ["maps", "materialx"] {
        let request = json!({"profile":profile, "outputs":["map?", "map*"]});
        let (files, _) = materialcraft_engine::material_bake::export(&s, &request, |_| Ok(Vec::new())).unwrap();

        assert!(files.iter().any(|file| file.file.ends_with(".png")));
        assert!(files.iter().any(|file| file.file.ends_with(".exr")));
    }
    for (id, expected) in [("map?", "map_.png"), ("map*", "map_.exr")] {
        let request = json!({"profile":"maps", "outputs":[id]});
        let (files, _) = materialcraft_engine::material_bake::export(&s, &request, |_| Ok(Vec::new())).unwrap();

        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file, expected);
    }
}

#[test]
fn export_requests_name_existing_outputs_and_color_spaces() {
    let (s, _) = session();
    let request = ExportRequest::from_params(&s, &json!({"outputs": ["first"], "colorSpaces": {"first": "Linear"}})).unwrap();
    assert!(request.includes("first") && !request.includes("second"));
    assert_eq!(request.color_space("first", "baseColor"), materialcraft_engine::ColorSpace::Linear);
    assert_eq!(request.color_space("second", "baseColor"), materialcraft_engine::ColorSpace::Srgb, "unset outputs follow their usage");
    assert_eq!(request.color_space("second", "normal"), materialcraft_engine::ColorSpace::Raw);

    for (params, expected) in [
        (json!({"outputs": []}), "no outputs selected"),
        (json!({"outputs": ["third"]}), "no output `third`"),
        (json!({"outputs": "first"}), "list of output identifiers"),
        (json!({"colorSpaces": {"third": "raw"}}), "no output `third`"),
        (json!({"colorSpaces": {"first": "cmyk"}}), "srgb, linear or raw"),
        (json!({"format": "tif"}), "unknown format `tif`"),
    ] {
        let error = ExportRequest::from_params(&s, &params).unwrap_err().to_string();
        assert!(error.contains(expected), "{params}: {error}");
    }
}
