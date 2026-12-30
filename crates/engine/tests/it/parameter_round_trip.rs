//! In-memory documents authored here exercise each container through a new session.
use materialcraft_engine::{
    Session,
    core::{BaseParameter, ExposedParameter, FunctionGraph, Graph, NodeId, OutputFormat, Package, ParameterInheritance, Value, ValueType},
    execute,
    formats::{material, project, sbs},
};
use serde_json::json;

fn connected(definition: &str) -> (Package, NodeId, NodeId) {
    let mut package = Package::new("Authoring");
    let mut graph = Graph::new("Entry");
    graph.size = [4; 2];
    graph.format = OutputFormat::F32;
    let source = graph.add_node(definition, [0.0; 2]);
    let output = graph.add_node("output", [0.0; 2]);
    graph.connect(source, "output", output, "input").unwrap();
    package.graphs.push(graph);
    (package, source, output)
}

fn round_trip(package: &Package, check: impl Fn(&mut Session)) {
    let xml = sbs::write_sbs(package).unwrap();
    let archive = project::ProjectFiles::build(package, project::SBS_ENTRY, true).unwrap().zip().unwrap();
    for loaded in [sbs::read_sbs(&xml, "example.sbs", &|_| None).unwrap(), project::read(&archive, "example.mcraft").unwrap()] {
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        check(&mut Session::new(loaded.pkg));
    }

    let bytes = material::write_material(package, 0).unwrap();
    let (published, entry) = material::read_material(&bytes).unwrap();
    let mut session = Session::new(published);
    session.graph = entry;
    check(&mut session);
}

fn id(session: &Session, definition: &str) -> NodeId {
    session.graph().unwrap().nodes.iter().find(|node| node.def == definition).unwrap().id
}

#[test]
fn floating_image_inputs_preserve_unbound_defaults_and_storage_precision() {
    for (definition, precision, format, default) in
        [("input_grayscale", "f32", OutputFormat::F32, [1.2, 1.2, 1.2, 1.0]), ("input_color", "f16", OutputFormat::F16, [1.75, -0.125, 0.25, 0.75])]
    {
        let (package, input, _) = connected(definition);
        let mut session = Session::new(package);
        execute(&mut session, "graph.node.base", &json!({"id":input,"format":precision})).unwrap();
        execute(&mut session, "graph.node.param", &json!({"id":input,"param":"default","value":default})).unwrap();

        round_trip(&session.pkg, |session| {
            let input = id(session, definition);
            let output = id(session, "output");
            let node = session.graph().unwrap().node(input).unwrap();
            assert_eq!(node.params["default"], Value::Color(default));
            assert_eq!(node.base.format_mode, ParameterInheritance::Absolute);
            let cooked = session.cook();
            assert_eq!(cooked.nodes[&input].base.format, format);
            let image = cooked.image(output, 0).unwrap();
            let channels = image.channels();
            assert_eq!(&image.data()[..channels], &default[..channels]);
        });
    }
}

#[test]
fn dds_exports_keep_per_output_settings_across_project_and_material_reopens() {
    use materialcraft_engine::{ExportRequest, file_cmds::export_outputs, formats};

    let (mut package, source, compressed) = connected("uniform");
    let graph = &mut package.graphs[0];
    let plain = graph.add_node("output", [0.0; 2]);
    graph.connect(source, "output", plain, "input").unwrap();
    for (id, name) in [(compressed, "packed"), (plain, "plain")] {
        graph.node_mut(id).unwrap().params.insert("identifier".into(), Value::Text(name.into()));
    }
    graph.node_mut(source).unwrap().params.insert("color".into(), Value::Color([0.125, 0.25, 0.75, 0.5]));
    let mut author = Session::new(package);
    for (param, value) in [("export_format", 9), ("mipmaps", 3)] {
        execute(&mut author, "graph.node.param", &json!({"id":compressed,"param":param,"value":value})).unwrap();
    }

    let original = author.graph().unwrap().node(compressed).unwrap().clone();
    let image = author.cook().image(compressed, 0).unwrap().clone();
    let packed = formats::DdsExport::new(&image, OutputFormat::F32).with_output(&original).unwrap().encode(false).unwrap();
    let plain = formats::encode(&image, "dds", formats::Depth::U8, false).unwrap();
    assert!(packed.len() < plain.len());

    round_trip(&author.pkg, |session| {
        let export = |format: &str| {
            let params = json!({"format":format, "depth":8, "pattern":"$(identifier)", "colorSpaces":{"packed":"raw","plain":"raw"}});
            export_outputs(session, &ExportRequest::from_params(session, &params).unwrap()).unwrap()
        };
        let textures = export("dds");
        assert_eq!(textures.iter().find(|f| f.file == "packed.dds").unwrap().bytes, packed);
        assert_eq!(textures.iter().find(|f| f.file == "plain.dds").unwrap().bytes, plain);

        let png = export("png");
        assert!(png.iter().all(|f| f.file.ends_with(".png")));
        assert_eq!(png[0].bytes, png[1].bytes);
        assert_eq!(png[0].bytes, formats::encode(&image, "png", formats::Depth::U8, false).unwrap());
    });
}

#[test]
fn published_material_keeps_a_bound_control_editable_with_its_authored_range() {
    use materialcraft_engine::{file_cmds, material_bake, material_cmds, new_session};

    let (mut package, blend, _) = connected("blend");
    let graph = &mut package.graphs[0];
    for (port, level) in [("foreground", 1.0), ("background", 0.0)] {
        let source = graph.add_node("uniform", [0.0; 2]);
        graph.node_mut(source).unwrap().params.insert("color".into(), Value::Color([level, level, level, 1.0]));
        graph.connect(source, "output", blend, port).unwrap();
    }
    let mut author = Session::new(package);
    execute(
        &mut author,
        "graph.exposed.add",
        &json!({
            "id":"coverage", "label":"Paint coverage", "editor":"input", "default":0.25,
            "min":0.125, "max":0.875, "clamp":true, "step":0.125, "bind":{"node":blend,"param":"opacity"}
        }),
    )
    .unwrap();
    let expected = material_bake::info(&author, &json!({})).unwrap();

    let bytes = material_cmds::material_bytes(&author, 0).unwrap();
    let mut opened = new_session();
    file_cmds::open_bytes(&mut opened, &bytes, Some("paint.mcmat".into())).unwrap();

    let info = material_bake::info(&opened, &json!({})).unwrap();
    assert_eq!(info["parameters"], expected["parameters"]);
    let control = &info["parameters"][0];
    assert_eq!(control["id"], "coverage");
    assert_eq!(control["label"], "Paint coverage");
    assert_eq!(control["default"], json!(Value::Float(0.25)));
    assert_eq!(control["editor"], "input");
    assert_eq!(control["min"], 0.125);
    assert_eq!(control["max"], 0.875);

    let output = id(&opened, "output");
    let brightness = |session: &mut Session| session.cook().image(output, 0).unwrap().mean()[0];
    let original = brightness(&mut opened);
    execute(&mut opened, "graph.exposed.set", &json!({"id":"coverage","value":0.75})).unwrap();
    assert!(brightness(&mut opened) > original);
    execute(&mut opened, "graph.exposed.reset", &json!({"id":"coverage"})).unwrap();
    assert_eq!(brightness(&mut opened), original);
}

#[test]
fn editing_graph_base_functions_keeps_their_results_and_stored_fallbacks_after_reopen() {
    let (mut package, _, _) = connected("uniform");
    let graph = &mut package.graphs[0];
    graph.seed = 21;
    graph.seed_mode = ParameterInheritance::Absolute;
    graph.absolute_output_size = Some([3, 2]);
    graph.exposed.push(ExposedParameter::new("detail", Value::Int(4)));
    let mut session = Session::new(package);
    let target = |param: &str| json!({"kind":"graphBase","parameter":param});
    let edit =
        |session: &mut Session, param: &str, edit: serde_json::Value| execute(session, "graph.function.edit", &json!({"target":target(param),"edit":edit}));
    for (param, value) in [("randomseed", Value::Int(21)), ("outputsize", Value::Int2([3, 2]))] {
        execute(&mut session, "graph.baseFunction", &json!({"param":param,"function":FunctionGraph::constant(value)})).unwrap();
    }
    let seed = session.graph().unwrap().seed_function.as_ref().unwrap().output.unwrap();
    edit(&mut session, "randomseed", json!({"action":"value","id":seed,"value":Value::Int(48)})).unwrap();

    // Building a new result incrementally must leave the old output in place.
    let add = |session: &mut Session, operation: &str, x: i32| {
        edit(session, "outputsize", json!({"action":"add","operation":operation,"at":[x,0]})).unwrap()["id"].as_u64().unwrap()
    };
    let pair = add(&mut session, "ivector2", 300);
    let source = add(&mut session, "get_integer1", 150);
    let before = session.pkg.clone();
    assert!(edit(&mut session, "outputsize", json!({"action":"output","id":source})).is_err());
    assert!(edit(&mut session, "randomseed", json!({"action":"value","id":seed,"value":Value::Float(0.5)})).is_err());
    assert!(
        execute(&mut session, "graph.function.set", &json!({"target":target("randomseed"),"function":FunctionGraph::constant(Value::Float(0.5))})).is_err()
    );
    assert_eq!(session.pkg, before);

    let names = execute(&mut session, "graph.function.variables", &json!({"target":target("outputsize"), "id":source})).unwrap();
    assert!(names["variables"].as_array().unwrap().iter().any(|variable| variable["name"] == "detail"));
    edit(&mut session, "outputsize", json!({"action":"value","id":source,"value":Value::Text("detail".into())})).unwrap();
    for input in [0, 1] {
        edit(&mut session, "outputsize", json!({"action":"connect","from":source,"to":pair,"input":input})).unwrap();
    }
    let previous = session.pkg.clone();
    edit(&mut session, "outputsize", json!({"action":"output","id":pair})).unwrap();
    let applied = session.pkg.clone();
    assert_ne!(applied, previous);
    execute(&mut session, "edit.undo", &json!({})).unwrap();
    assert_eq!(session.pkg, previous);
    execute(&mut session, "edit.redo", &json!({})).unwrap();
    assert_eq!(session.pkg, applied);

    round_trip(&applied, |session| {
        let uniform = id(session, "uniform");
        let resolved = |session: &mut Session| {
            let cooked = &session.cook().nodes[&uniform];
            assert!(cooked.error.is_none(), "{:?}", cooked.error);
            (cooked.base.seed, cooked.base.size)
        };
        assert_eq!(resolved(session), (48, [16, 16]));
        assert!(execute(session, "graph.exposed.delete", &json!({"id":"detail"})).is_err());
        execute(session, "graph.exposed.set", &json!({"id":"detail","value":5})).unwrap();
        assert_eq!(resolved(session), (48, [32, 32]));
        for param in ["randomseed", "outputsize"] {
            execute(session, "graph.baseFunction", &json!({"param":param,"function":null})).unwrap();
        }
        assert_eq!(resolved(session), (21, [8, 4]));
    });
}

#[test]
fn graph_base_edits_and_undo_respect_a_background_host_with_matching_operation_ids() {
    use materialcraft_engine::{FunctionGraphTarget, GraphTarget};

    let (mut package, _, _) = connected("uniform");
    package.graphs[0].seed_function = Some(FunctionGraph::constant(Value::Int(13)));
    let mut session = Session::new(package);
    let owner = GraphTarget::active(&session);
    let target = FunctionGraphTarget::GraphBase { parameter: BaseParameter::RandomSeed };
    let original = target.current(&session).unwrap().clone();
    let id = original.output.unwrap();
    execute(&mut session, "file.newPackage", &json!({"name":"Second"})).unwrap();
    execute(&mut session, "graph.baseFunction", &json!({"param":"randomseed","function":FunctionGraph::constant(Value::Int(18))})).unwrap();
    let active = session.pkg.clone();
    let patch = json!({"document":owner.document, "graph":owner.graph,"target":target,"edit":{"action":"value","value":Value::Int(36),"id":id}});
    execute(&mut session, "graph.function.edit", &patch).unwrap();
    assert_eq!(target.in_graph(owner.get(&session).unwrap()).unwrap().node(id).unwrap().value, Some(Value::Int(36)));
    assert_eq!(session.pkg, active);
    execute(&mut session, "edit.undo", &json!({"document":owner.document})).unwrap();
    assert_eq!(target.in_graph(owner.get(&session).unwrap()).unwrap(), &original);
    assert_eq!(session.pkg, active);
}

#[test]
fn separate_grayscale_drivers_still_respond_to_input_edits() {
    let (mut package, gray, _) = connected("grayscale_conversion");
    let graph = &mut package.graphs[0];
    let uniform = graph.add_node("uniform", [0.0; 2]);
    graph.node_mut(uniform).unwrap().params.insert("color".into(), Value::Color([1.0, 0.0, 0.0, 1.0]));
    graph.connect(uniform, "output", gray, "input").unwrap();
    graph.exposed.push(ExposedParameter::new("weight", Value::Float(0.5)));
    graph.inputs.insert("weight".into(), Value::Float(0.875));
    let node = graph.node_mut(gray).unwrap();
    node.params.insert("red".into(), Value::Float(0.25));
    node.functions.insert("red".into(), FunctionGraph::input("weight", ValueType::Float));
    for channel in ["green", "blue", "alpha"] {
        node.functions.insert(channel.into(), FunctionGraph::constant(Value::Float(0.0)));
    }

    round_trip(&package, |session| {
        let gray = id(session, "grayscale_conversion");
        let output = id(session, "output");
        let red = |session: &mut Session| session.cook().image(output, 0).unwrap().mean()[0];
        assert!((red(session) - 0.875).abs() < 1e-6);
        assert_eq!(session.graph().unwrap().node(gray).unwrap().functions.len(), 4);
        execute(session, "graph.exposed.set", &json!({"id":"weight", "value":0.625})).unwrap();
        assert!((red(session) - 0.625).abs() < 1e-6);
        execute(session, "graph.node.function", &json!({"id":gray,"param":"red","remove":true})).unwrap();
        assert!((red(session) - 0.25).abs() < 1e-6);
    });
}

#[test]
fn graph_ports_keep_drivers_separate_from_static_declarations() {
    let (mut package, _, output) = connected("uniform");
    let graph = &mut package.graphs[0];
    for (definition, value) in
        [("input_color", Value::Color([0.9, 0.6, 0.3, 1.0])), ("input_grayscale", Value::Color([0.25; 4])), ("input_value", Value::Float(0.75))]
    {
        let input = graph.add_node(definition, [0.0; 2]);
        let node = graph.node_mut(input).unwrap();
        node.params.insert("identifier".into(), Value::Text(definition.into()));
        node.functions.insert("default".into(), FunctionGraph::constant(value));
        if definition == "input_value" {
            node.params.insert("default".into(), Value::Float(0.25));
            for name in ["description", "group", "user_data"] {
                node.functions.insert(name.into(), FunctionGraph::constant(Value::Text(name.into())));
            }
        }
    }
    for node in graph.nodes.iter_mut().filter(|node| node.is_graph_port()) {
        node.functions.insert("usage".into(), FunctionGraph::constant(Value::Int(1)));
    }
    let base = &mut graph.node_mut(output).unwrap().base;
    base.seed = 27;
    base.seed_mode = ParameterInheritance::Absolute;
    base.functions.insert(BaseParameter::RandomSeed, FunctionGraph::constant(Value::Int(12)));

    round_trip(&package, |session| {
        let graph = session.graph().unwrap();
        for original in package.graphs[0].nodes.iter().filter(|node| node.is_graph_port()) {
            let node = graph.node(id(session, &original.def)).unwrap();
            assert!(node.functions.keys().eq(original.functions.keys()), "{}", node.def);
            if node.def == "input_value" {
                assert_eq!(node.params["default"], original.params["default"]);
            }
        }
        let output = &graph.node(id(session, "output")).unwrap().base;
        assert_eq!(output.seed, 27);
        assert!(output.functions.contains_key(&BaseParameter::RandomSeed));
        let input = id(session, "input_value");
        assert_eq!(session.cook().nodes[&input].parameters["default"], Value::Float(0.75));
    });
}

#[test]
fn removing_drivers_restores_the_authored_filter_and_base_values() {
    let (mut package, blur, _) = connected("blur");
    let node = package.graphs[0].node_mut(blur).unwrap();
    node.params.insert("intensity".into(), Value::Float(2.25));
    node.base.seed_mode = ParameterInheritance::Absolute;
    node.base.seed = 34;
    node.functions.insert("intensity".into(), FunctionGraph::constant(Value::Float(0.875)));
    node.base.functions.insert(BaseParameter::RandomSeed, FunctionGraph::constant(Value::Int(19)));

    round_trip(&package, |session| {
        let blur = id(session, "blur");
        for (base, name, driven, fallback) in
            [(false, "intensity", Value::Float(0.875), Value::Float(2.25)), (true, "randomseed", Value::Int(19), Value::Int(34))]
        {
            let value = |session: &mut Session, has_driver: bool| {
                let result = &session.cook().nodes[&blur];
                if !base {
                    return result.parameters[name].clone();
                }

                // The evaluator omits the base value map when the last driver is removed
                let seed = Value::Int(result.base.seed as i32);
                if has_driver {
                    assert_eq!(result.base_values[&BaseParameter::RandomSeed], seed);
                } else {
                    assert_eq!(BaseParameter::RandomSeed.value(&session.graph().unwrap().node(blur).unwrap().base), seed);
                }
                seed
            };
            assert_eq!(value(session, true), driven);
            execute(session, "graph.node.function", &json!({"id":blur,"base":base,"param":name,"remove":true})).unwrap();
            assert_eq!(value(session, false), fallback);
        }
    });
}

#[test]
fn instance_overrides_do_not_collide_with_base_values_or_functions() {
    let (mut package, instance, _) = connected("graph_instance");
    let mut helper = Graph::new("Helper");
    let uniform = helper.add_node("uniform", [0.0; 2]);
    let output = helper.add_node("output", [0.0; 2]);
    helper.connect(uniform, "output", output, "input").unwrap();
    let node = package.graphs[0].node_mut(instance).unwrap();
    node.params.insert("graph".into(), Value::Text(helper.name.clone()));
    node.base.format = OutputFormat::F16;
    node.base.format_mode = ParameterInheritance::Absolute;
    for (name, value) in [("quality", 0.875), ("format", 0.75), ("normalField", 0.625), ("randomseed", 0.5)] {
        helper.exposed.push(ExposedParameter::new(name, Value::Float(0.0)));
        node.params.insert(name.into(), Value::Float(value));
    }
    node.functions.insert("randomseed".into(), FunctionGraph::constant(Value::Float(0.25)));
    node.bindings.insert("normalField".into(), "driver".into());
    package.graphs[0].exposed.push(ExposedParameter::new("driver", Value::Float(0.25)));
    package.graphs.push(helper);

    round_trip(&package, |session| {
        let instance = id(session, "graph_instance");
        let node = session.graph().unwrap().node(instance).unwrap();
        assert_eq!(node.base.format, OutputFormat::F16);
        assert!(node.base.functions.is_empty());
        assert!(node.functions.contains_key("randomseed"));
        assert_eq!(node.bindings, package.graphs[0].nodes[0].bindings);
        for name in ["quality", "format", "normalField", "randomseed"] {
            assert_eq!(node.params[name], package.graphs[0].nodes[0].params[name]);
        }
    });
}

#[test]
fn older_instance_overrides_are_distinguished_by_their_value_type() {
    let xml = br#"<package><content>
        <graph><identifier v="Entry"/><compNodes><compNode><uid v="1"/><compImplementation>
        <compInstance><path v="pkg:///Helper"/><parameters>
          <parameter><name v="format"/><relativeTo v="0"/><paramValue><constantValueInt32 v="2"/></paramValue></parameter>
          <parameter><name v="format"/><relativeTo v="0"/><paramValue><constantValueFloat1 v="0.75"/></paramValue></parameter>
          <parameter><name v="quality"/><relativeTo v="0"/><paramValue><constantValueFloat1 v="0.875"/></paramValue></parameter>
        </parameters></compInstance></compImplementation></compNode></compNodes></graph>
        <graph><identifier v="Helper"/></graph>
    </content></package>"#;

    let loaded = sbs::read_sbs(xml, "previous.sbs", &|_| None).unwrap();
    assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
    let node = &loaded.pkg.graphs[0].nodes[0];
    assert_eq!(node.base.format, OutputFormat::F16);
    assert_eq!(node.params["format"], Value::Float(0.75));
    assert_eq!(node.params["quality"], Value::Float(0.875));
}

#[test]
fn metadata_urls_follow_moves_and_keep_metadata_only_assets_when_published() {
    use materialcraft_engine::core::{Resource, ResourceBytes};

    let (mut package, bitmap, output) = connected("bitmap");
    for (name, bytes) in [("Palette", vec![1]), ("TagOnly", vec![2])] {
        package.resources.push(Resource::new(name, format!("{name}.png"), ResourceBytes::new(bytes)));
    }
    package.graphs[0].node_mut(bitmap).unwrap().params.insert("resource".into(), Value::Text("Palette".into()));
    let mut session = Session::new(package);
    execute(
        &mut session,
        "graph.node.port_settings",
        &json!({"id":output, "metadata":[
            {"type":"url","key":"map","value":"Resources/Palette"},
            {"type":"url","key":"tag","value":"Resources/TagOnly"},
            {"type":"string","key":"text","value":"Resources/Palette"}
        ]}),
    )
    .unwrap();
    execute(&mut session, "folder.create", &json!({"parent":"Resources","name":"Color"})).unwrap();
    execute(&mut session, "explorer.move", &json!({"resource":"Palette","parent":"Resources/Color"})).unwrap();
    execute(&mut session, "folder.rename", &json!({"folder":"Resources/Color","name":"Swatches"})).unwrap();

    round_trip(&session.pkg, |session| {
        let node = session.graph().unwrap().node(id(session, "output")).unwrap();
        let entries = &node.port_metadata.as_ref().unwrap().entries;
        assert_eq!(entries[2].value, "Resources/Palette");
        for (entry, expected) in entries.iter().zip([1, 2]) {
            let resource = session.pkg.resources.iter().find(|resource| resource.sbs_path() == entry.value).unwrap();
            assert_eq!(resource.bytes.as_slice(), &[expected]);
        }
        assert_eq!(session.pkg.resources.len(), 2);
    });
}

#[test]
fn publication_resolves_url_paths_in_their_own_package_or_reports_a_missing_asset() {
    use materialcraft_engine::core::{GraphPortMetadata, MetadataEntry, MetadataKind, Resource, ResourceBytes};

    let (mut package, _, output) = connected("uniform");
    let mut linked = Package::new("External");
    let resource = Resource::new("Linked", "link.png", ResourceBytes::new(vec![3]));
    let path = resource.sbs_path();
    linked.resources.push(resource);
    package.graphs[0].node_mut(output).unwrap().port_metadata = Some(
        GraphPortMetadata {
            entries: vec![MetadataEntry { key: "map".into(), value: path, kind: MetadataKind::Url, package: "external.sbs".into() }],
            ..Default::default()
        }
        .into(),
    );

    assert!(material::write_material(&package, 0).is_err());
    package.dependencies.insert("external.sbs".into(), linked.into());
    let bytes = material::write_material(&package, 0).unwrap();
    let (published, entry) = material::read_material(&bytes).unwrap();
    let output = published.graphs[entry].nodes.iter().find(|node| node.def == "output").unwrap();
    let url = &output.port_metadata.as_ref().unwrap().entries[0];
    assert!(url.package.is_empty());
    assert_eq!(published.resources[0].sbs_path(), url.value);
    assert_eq!(published.resources[0].bytes.as_slice(), &[3]);
}

#[test]
fn custom_labels_are_independent_of_filter_and_instance_names() {
    let (mut package, instance, _) = connected("graph_instance");
    let mut helper = Graph::new("Helper");
    let uniform = helper.add_node("uniform", [0.0; 2]);
    let output = helper.add_node("output", [0.0; 2]);
    helper.connect(uniform, "output", output, "input").unwrap();
    helper.node_mut(uniform).unwrap().label = "A & B".into();
    let node = package.graphs[0].node_mut(instance).unwrap();
    node.params.insert("graph".into(), Value::Text(helper.name.clone()));
    node.label = "Custom instance".into();
    let mut parameter = ExposedParameter::new("intensity", Value::Float(1.0));
    parameter.label.clear();
    package.graphs[0].exposed.push(parameter);
    package.graphs.push(helper);

    round_trip(&package, |session| {
        assert!(session.graph().unwrap().exposed[0].label.is_empty());
        for definition in ["uniform", "graph_instance", "output"] {
            let label = |package: &Package| package.graphs.iter().flat_map(|graph| &graph.nodes).find(|node| node.def == definition).unwrap().label.clone();
            assert_eq!(label(&session.pkg), label(&package));
        }
    });
}

#[test]
fn stroke_text_publishes_without_a_font_asset() {
    use materialcraft_engine::nodes::atomic::{BUILTIN_STROKE_FONT, uses_builtin_font};

    let (mut package, text, _) = connected("text");
    let node = package.graphs[0].node_mut(text).unwrap();
    node.params.insert("text".into(), Value::Text("ABC".into()));
    node.params.insert("fontdata".into(), Value::Text(BUILTIN_STROKE_FONT.into()));
    let bytes = material::write_material(&package, 0).unwrap();
    let (published, entry) = material::read_material(&bytes).unwrap();

    assert!(published.resources.is_empty());
    assert!(published.graphs[entry].nodes.iter().any(uses_builtin_font));
}

#[test]
fn named_values_cannot_redirect_numbered_images_or_replace_an_output() {
    for (definition, native, slot) in [("pixel_processor", "input", 0), ("value_processor", "input:3", 3), ("fx_map", "inputpattern:3", 3)] {
        let (mut package, owner, _) = connected(definition);
        let graph = &mut package.graphs[0];
        let image = graph.add_node("uniform", [0.0; 2]);
        graph.node_mut(image).unwrap().params.insert("color".into(), Value::Color([0.75; 4]));
        if definition != "fx_map" {
            let mut function = FunctionGraph::default();
            let position = function.add_constant(Value::Float2([0.5, 0.5]));
            function.output = Some(function.add("samplelum", &[position], Some(Value::Int2([slot, 1]))));
            graph.node_mut(owner).unwrap().params.insert("function".into(), Value::Function(Box::new(function)));
        }
        let value = graph.add_node("input_value", [0.0; 2]);
        graph.node_mut(value).unwrap().params.insert("default".into(), Value::Float(0.25));
        let output = graph.add_node("output", [0.0; 2]);
        graph.node_mut(output).unwrap().params.insert("identifier".into(), Value::Text("check_image".into()));
        graph.connect(image, "output", output, "input").unwrap();
        let mut session = Session::new(package);
        let prefix = materialcraft_engine::nodes::image_input_prefix(definition).unwrap();
        let port = format!("{prefix}{slot}");
        execute(&mut session, "graph.node.image_input", &json!({"id":owner,"index":slot})).unwrap();
        execute(&mut session, "graph.connect", &json!({"from":image,"to":owner,"toPort":port})).unwrap();
        for (node, name) in [(owner, native), (output, "inputNodeOutput")] {
            execute(&mut session, "graph.node.value_input", &json!({"id":node,"name":name})).unwrap();
            execute(&mut session, "graph.connect", &json!({"from":value,"to":node,"toPort":name})).unwrap();
        }

        round_trip(&session.pkg, |session| {
            let graph = session.graph().unwrap();
            let owner = id(session, definition);
            let output = graph.nodes.iter().find(|node| materialcraft_engine::eval::identifier(node) == "check_image").unwrap().id;
            let image = id(session, "uniform");
            let value = id(session, "input_value");
            for (node, socket, extra) in [(owner, port.as_str(), native), (output, "input", "inputNodeOutput")] {
                assert_eq!(graph.input_of(node, socket).unwrap().from, image);
                assert_eq!(graph.input_of(node, extra).unwrap().from, value);
            }
            let cooked = session.cook();
            assert!((cooked.image(output, 0).unwrap().mean()[0] - 0.75).abs() < 1e-6);
            if definition == "pixel_processor" {
                assert!((cooked.image(owner, 0).unwrap().mean()[0] - 0.75).abs() < 1e-6);
            } else if definition == "value_processor" {
                assert_eq!(cooked.value(owner, 0), Some(&Value::Float(0.75)));
            }
        });
    }
}

#[test]
fn omitted_image_slots_keep_their_indices_and_do_not_redirect_sampling() {
    use materialcraft_engine::core::{PatternGraph, PatternNodeKind};

    for definition in ["pixel_processor", "value_processor", "fx_map"] {
        let (mut package, owner, _) = connected(definition);
        let graph = &mut package.graphs[0];
        let source = graph.add_node("uniform", [0.0; 2]);
        graph.node_mut(source).unwrap().params.insert("color".into(), Value::Color([0.75; 4]));
        let prefix = materialcraft_engine::nodes::image_input_prefix(definition).unwrap();
        if definition == "fx_map" {
            let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
            pattern.nodes[0].parameters.insert("patterntype".into(), Value::Int(259));
            graph.node_mut(owner).unwrap().params.insert("pattern".into(), Value::PatternGraph(Box::new(pattern)));
        } else {
            let mut function = FunctionGraph::default();
            let position = function.add_constant(Value::Float2([0.5, 0.5]));
            function.output = Some(function.add("samplelum", &[position], Some(Value::Int2([3, 1]))));
            graph.node_mut(owner).unwrap().params.insert("function".into(), Value::Function(Box::new(function)));
        }
        if definition == "value_processor" {
            let extra = graph.add_node("output", [0.0; 2]);
            graph.node_mut(extra).unwrap().params.insert("identifier".into(), Value::Text("image".into()));
            graph.connect(source, "output", extra, "input").unwrap();
        }
        let mut session = Session::new(package);
        let port = |index| format!("{prefix}{index}");
        let slot = |session: &mut Session, index: i32, remove| execute(session, "graph.node.image_input", &json!({"id":owner,"index":index,"remove":remove}));
        let wire = |session: &mut Session, index| execute(session, "graph.connect", &json!({"from":source,"to":owner,"toPort":port(index)})).unwrap();
        wire(&mut session, 0);
        slot(&mut session, 3, false).unwrap();
        wire(&mut session, 3);
        slot(&mut session, 9, false).unwrap();
        execute(&mut session, "graph.disconnect", &json!({"to":owner,"toPort":port(0)})).unwrap();
        slot(&mut session, 1, true).unwrap();
        let snapshot = session.pkg.clone();
        assert!(slot(&mut session, 3, true).is_err());
        assert!(slot(&mut session, -1, false).is_err());
        assert!(slot(&mut session, 256, false).is_err());
        assert!(execute(&mut session, "graph.node.value_input", &json!({"id":owner,"name":port(3)})).is_err());
        assert_eq!(session.pkg, snapshot);
        execute(&mut session, "edit.undo", &json!({})).unwrap();
        assert!(session.input_ports(owner).contains(&port(1)));
        execute(&mut session, "edit.redo", &json!({})).unwrap();
        assert_eq!(session.pkg, snapshot);

        round_trip(&snapshot, |session| {
            let owner = id(session, definition);
            let visible = session.input_ports(owner);
            assert!(!visible.contains(&port(1)));
            assert!(visible.contains(&port(4)) && visible.contains(&port(9)));
            assert_eq!(session.graph().unwrap().input_of(owner, &port(3)).unwrap().from, id(session, "uniform"));
            let result = session.cook();
            assert!(result.nodes[&owner].error.is_none(), "{definition}: {:?}", result.nodes[&owner].error);
            if definition == "pixel_processor" {
                assert!((result.image(owner, 0).unwrap().mean()[0] - 0.75).abs() < 1e-6);
            } else if definition == "value_processor" {
                assert_eq!(result.value(owner, 0), Some(&Value::Float(0.75)));
            }
            execute(session, "graph.node.image_input", &json!({"id":owner,"index":1})).unwrap();
            assert!(session.input_ports(owner).contains(&port(1)));
        });
    }
}

#[test]
fn selecting_zero_on_a_packed_pattern_changes_the_effective_slot_and_undo_restores_it() {
    use materialcraft_engine::core::{PatternGraph, PatternNodeKind};

    let (mut package, owner, _) = connected("fx_map");
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let root = pattern.nodes[0].id;
    pattern.nodes[0].parameters.insert("patterntype".into(), Value::Int(259));
    package.graphs[0].node_mut(owner).unwrap().params.insert("pattern".into(), Value::PatternGraph(Box::new(pattern)));
    let mut session = Session::new(package);
    let selected = |session: &Session| {
        let Value::PatternGraph(pattern) = &session.graph().unwrap().node(owner).unwrap().params["pattern"] else { unreachable!() };
        let params = &pattern.nodes[0].parameters;
        materialcraft_engine::nodes::pattern::fixed_image_slot(
            params["patterntype"].as_i32().unwrap(),
            params.get("imageindex").and_then(Value::as_i32).unwrap_or_default(),
        )
    };
    let before = selected(&session);

    execute(&mut session, "graph.pattern.edit", &json!({"id":owner,"edit":{"action":"selectImage","id":root,"index":0}})).unwrap();
    assert_eq!(selected(&session), Some(0));
    execute(&mut session, "edit.undo", &json!({})).unwrap();
    assert_eq!(selected(&session), before);
    assert_ne!(before, Some(0));

    let Value::PatternGraph(pattern) = session.graph_mut().unwrap().node_mut(owner).unwrap().params.get_mut("pattern").unwrap() else { unreachable!() };
    pattern.nodes[0].parameters.insert("patterntype".into(), Value::Function(Box::new(FunctionGraph::constant(Value::Int(259)))));
    let before = session.pkg.clone();
    assert!(execute(&mut session, "graph.pattern.edit", &json!({"id":owner,"edit":{"action":"selectImage","id":root,"index":0}})).is_err());
    assert_eq!(session.pkg, before);
}

#[test]
fn traversal_assignments_are_suggested_only_during_pattern_traversal() {
    use materialcraft_engine::core::{PatternGraph, PatternNodeKind};

    let (mut package, owner, _) = connected("fx_map");
    let mut pattern = PatternGraph::with_root(PatternNodeKind::Quadrant);
    let root = pattern.nodes[0].id;
    let mut assignment = FunctionGraph::default();
    let constant = assignment.add_constant(Value::Float(0.5));
    let set = assignment.add("set", &[constant], Some(Value::Text("phase".into())));
    assignment.output = Some(assignment.add("vector2", &[set, set], None));
    let params = &mut pattern.nodes[0].parameters;
    params.insert("branchoffset".into(), Value::Function(Box::new(assignment)));
    let mut lookup = FunctionGraph::default();
    let id = lookup.add("isdefined", &[], Some(Value::Text(String::new())));
    lookup.output = Some(id);
    for parameter in ["imagepremul", "patternrotation"] {
        params.insert(parameter.into(), Value::Function(Box::new(lookup.clone())));
    }
    // The ancestor is stored last. Its assignment must not replace the nearer one.
    let parent = pattern.add(PatternNodeKind::Quadrant).unwrap();
    pattern.root = Some(parent);
    let ancestor = pattern.nodes.iter_mut().find(|node| node.id == parent).unwrap();
    ancestor.children[0] = Some(root);
    let mut assignment = FunctionGraph::default();
    let integer = assignment.add_constant(Value::Int(1));
    assignment.output = Some(assignment.add("set", &[integer], Some(Value::Text("phase".into()))));
    ancestor.parameters.insert("imageindex".into(), Value::Function(Box::new(assignment)));
    package.graphs[0].node_mut(owner).unwrap().params.insert("pattern".into(), Value::PatternGraph(Box::new(pattern)));
    let session = Session::new(package);
    let suggested = |parameter: &str| {
        let target = materialcraft_engine::FunctionGraphTarget::Pattern { owner, node: root, parameter: parameter.to_owned() };
        target.variables(&session, id).unwrap().into_iter().find(|name| name.name == "phase").map(|name| name.value_type)
    };
    assert_eq!(suggested("patternrotation"), Some(materialcraft_engine::core::ValueType::Float));
    assert!(suggested("imagepremul").is_none());
}
