use materialcraft_formats::sbs::{read_sbs, write_sbs};
use serde_json::json;

#[test]
fn native_graph_attributes_load_and_survive_sbs_save() {
    for kind in ["graph", "function"] {
        let body = if kind == "function" { "<type v=\"256\"/><paramValue><dynamicValue><paramNodes/></dynamicValue></paramValue>" } else { "" };
        let xml = format!(
            r#"<package><content><{kind}><identifier v="Stable_identifier"/><attributes>
            <label v="Readable &amp; non-unique label"/><description v="First line&#10;&lt;p&gt;Second line&lt;/p&gt;"/>
            <category v="Tools/Math"/><author v="Example author"/><authorURL v="https://example.org/?a=1&amp;b=2"/>
            <tags v="math utility"/><hideInLibrary v="1"/><group v="Utilities"/><userdata v="pipeline=example"/>
            </attributes>{body}</{kind}></content></package>"#
        );
        let imported = read_sbs(xml.as_bytes(), "attributes.sbs", &|_| None).unwrap().pkg;
        let expected = json!({"label": "Readable & non-unique label", "description": "First line\n<p>Second line</p>",
            "category": "Tools/Math", "author": "Example author", "authorUrl": "https://example.org/?a=1&b=2",
            "tags": "math utility", "hideInLibrary": true, "group": "Utilities", "userData": "pipeline=example"});

        assert_eq!(serde_json::to_value(&imported.graphs[0].attributes).unwrap(), expected, "{kind} import");

        let bytes = write_sbs(&imported).unwrap();
        let saved = read_sbs(&bytes, "saved.sbs", &|_| None).unwrap().pkg;

        assert_eq!(saved.graphs[0].name, "Stable_identifier");
        assert_eq!(serde_json::to_value(&saved.graphs[0].attributes).unwrap(), expected, "{kind} save");

        let xml = String::from_utf8(bytes).unwrap();

        assert!(xml.contains("<authorURL v="));
        assert!(xml.contains("<userdata v="));
        assert!(xml.contains("<hideInLibrary v=\"1\"/>"));
    }
}

#[test]
fn graph_types_load_in_both_spellings_and_survive_a_save() {
    for (stored, id) in [("string(&quot;decal_material&quot;)", "decal_material"), ("texture_generator", "texture_generator"), ("string(&quot;&quot;)", "")] {
        let xml = format!(r#"<package><content><graph><identifier v="Typed"/><graphtype v="{stored}"/></graph></content></package>"#);
        let imported = read_sbs(xml.as_bytes(), "typed.sbs", &|_| None).unwrap().pkg;

        assert_eq!(imported.graphs[0].attributes.graph_type, id, "{stored}");

        let bytes = write_sbs(&imported).unwrap();
        let saved = read_sbs(&bytes, "saved.sbs", &|_| None).unwrap().pkg;

        assert_eq!(saved.graphs[0].attributes.graph_type, id, "{stored} save");

        // A graph without a type writes no type line
        let xml = String::from_utf8(bytes).unwrap();

        assert_eq!(xml.contains("<graphtype"), !id.is_empty(), "{stored} line");
        if !id.is_empty() {
            assert!(xml.contains(&format!(r#"<graphtype v="{id}"/>"#)));
        }
    }
}

#[test]
fn an_input_visibility_condition_survives_a_save() {
    let xml = br#"<package><content><graph><identifier v="Shown"/><paraminputs><paraminput><identifier v="amount"/><uid v="2"/>
        <type v="256"/><defaultValue><constantValueFloat1 v="0.5"/></defaultValue>
        <visibleIf v="input[&quot;mode&quot;] == 1 &amp;&amp; !input.invert"/></paraminput></paraminputs></graph></content></package>"#;
    let imported = read_sbs(xml, "shown.sbs", &|_| None).unwrap().pkg;
    let condition = imported.graphs[0].exposed[0].visible_if.clone();

    assert_eq!(condition, "input[\"mode\"] == 1 && !input.invert");

    let saved = read_sbs(&write_sbs(&imported).unwrap(), "saved.sbs", &|_| None).unwrap().pkg;

    assert_eq!(saved.graphs[0].exposed[0].visible_if, condition);
}

#[test]
fn a_list_with_its_own_stored_values_keeps_them_through_a_save() {
    let xml = br#"<package><content><graph><identifier v="Paths"/><paraminputs><paraminput><identifier v="startup"/><uid v="2"/>
        <type v="16"/><defaultValue><constantValueInt1 v="10"/></defaultValue><defaultWidget><name v="dropdownlist"/><options>
        <option><name v="parameters"/><value v="0;0;First;1;Second;10;Tenth;1000;Custom"/></option></options></defaultWidget>
        </paraminput></paraminputs></graph></content></package>"#;
    let imported = read_sbs(xml, "paths.sbs", &|_| None).unwrap().pkg;
    let input = &imported.graphs[0].exposed[0];

    assert_eq!(input.options.len(), 4);
    assert_eq!(input.option_values, [0, 1, 10, 1000]);
    assert_eq!(input.default.as_i32(), Some(10), "the stored value stays the value, not a position");

    let bytes = write_sbs(&imported).unwrap();

    assert!(std::str::from_utf8(&bytes).unwrap().contains(r#"<value v="2;0;First;1;Second;10;Tenth;1000;Custom"/>"#));
    let saved = read_sbs(&bytes, "saved.sbs", &|_| None).unwrap().pkg;
    let input = &saved.graphs[0].exposed[0];

    assert_eq!((input.options.len(), input.option_values.as_slice(), input.default.as_i32()), (4, [0, 1, 10, 1000].as_slice(), Some(10)));
}

#[test]
fn output_description_group_and_user_data_survive_a_save() {
    let xml = br#"<package><content><graph><identifier v="Out"/>
        <graphOutputs><graphoutput><identifier v="basecolor"/><uid v="7"/><attributes><label v="Base"/><description v="Albedo of the surface"/></attributes>
        <usages><usage><name v="baseColor"/><colorspace v="linear"/></usage></usages><group v="Surface"/></graphoutput></graphOutputs>
        <compNodes><compNode><uid v="9"/><compImplementation><compOutputBridge><output v="7"/></compOutputBridge></compImplementation></compNode></compNodes>
        <root><rootOutputs><rootOutput><output v="7"/><format v="0"/><usertag v="pipeline tag"/></rootOutput></rootOutputs></root>
        </graph></content></package>"#;
    let text = |package: &materialcraft_core::Package, name: &str| match package.graphs[0].nodes[0].params.get(name) {
        Some(materialcraft_core::Value::Text(text)) => text.clone(),
        _ => String::new(),
    };
    let imported = read_sbs(xml, "out.sbs", &|_| None).unwrap().pkg;
    let expected = ["Albedo of the surface", "Surface", "pipeline tag", "linear"];

    assert_eq!(["description", "group", "user_data", "usage_color_space"].map(|name| text(&imported, name)), expected);

    let saved = read_sbs(&write_sbs(&imported).unwrap(), "saved.sbs", &|_| None).unwrap().pkg;

    assert_eq!(saved.graphs[0].nodes[0].label, "Base");
    assert_eq!(["description", "group", "user_data", "usage_color_space"].map(|name| text(&saved, name)), expected);
}

#[test]
fn image_input_label_description_group_and_user_data_survive_a_save() {
    let xml = br#"<package><content><graph><identifier v="In"/>
        <paraminputs><paraminput><identifier v="albedo"/><uid v="3"/><attributes><label v="Albedo"/><description v="Surface colour"/><usertags v="tag"/></attributes>
        <isConnectable v="1"/><type v="1"/><defaultValue><constantValueFloat4 v="0.5 0.5 0.5 1"/></defaultValue><group v="Inputs"/></paraminput></paraminputs>
        <compNodes><compNode><uid v="9"/><compImplementation><compInputBridge><entry v="3"/></compInputBridge></compImplementation></compNode></compNodes>
        </graph></content></package>"#;
    let texts = |package: &materialcraft_core::Package| {
        let node = &package.graphs[0].nodes[0];
        let text = |name: &str| match node.params.get(name) {
            Some(materialcraft_core::Value::Text(text)) => text.clone(),
            _ => String::new(),
        };
        [node.label.clone(), text("description"), text("group"), text("user_data")]
    };
    let imported = read_sbs(xml, "in.sbs", &|_| None).unwrap().pkg;
    let expected = ["Albedo", "Surface colour", "Inputs", "tag"].map(String::from);

    assert_eq!(texts(&imported), expected);

    let saved = read_sbs(&write_sbs(&imported).unwrap(), "saved.sbs", &|_| None).unwrap().pkg;

    assert_eq!(texts(&saved), expected);
}

#[test]
fn an_output_export_format_and_mipmaps_survive_a_save() {
    let xml = br#"<package><content><graph><identifier v="Out"/>
        <graphOutputs><graphoutput><identifier v="basecolor"/><uid v="7"/></graphoutput></graphOutputs>
        <compNodes><compNode><uid v="9"/><compImplementation><compOutputBridge><output v="7"/></compOutputBridge></compImplementation></compNode></compNodes>
        <root><rootOutputs><rootOutput><output v="7"/><format v="17"/><mipmaps v="3"/><usertag v=""/></rootOutput></rootOutputs></root>
        </graph></content></package>"#;
    let imported = read_sbs(xml, "out.sbs", &|_| None).unwrap().pkg;
    let bytes = write_sbs(&imported).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();

    assert!(text.contains(r#"<format v="17"/>"#), "the stored format number survives");
    assert!(text.contains(r#"<mipmaps v="3"/>"#), "the mipmap levels survive");

    let saved = read_sbs(&bytes, "saved.sbs", &|_| None).unwrap().pkg;
    let node = &saved.graphs[0].nodes[0];

    assert_eq!(node.params.get("export_format"), imported.graphs[0].nodes[0].params.get("export_format"));
    assert_eq!(node.params.get("mipmaps"), imported.graphs[0].nodes[0].params.get("mipmaps"));
}

#[test]
fn an_unassigned_and_an_explicit_stroke_font_remain_distinct_after_save() {
    use materialcraft_core::{Graph, Package, Value};
    use materialcraft_nodes::atomic::{BUILTIN_STROKE_FONT, uses_builtin_font};

    let mut graph = Graph::new("Lettering");
    graph.add_node("text", [0.0; 2]);
    let strokes = graph.add_node("text", [1.0; 2]);
    graph.node_mut(strokes).unwrap().params.insert("fontdata".into(), Value::Text(BUILTIN_STROKE_FONT.into()));
    let mut pkg = Package::new("Labels");
    pkg.graphs.push(graph);
    let imported = read_sbs(&write_sbs(&pkg).unwrap(), "labels.sbs", &|_| None).unwrap().pkg;
    let nodes = &imported.graphs[0].nodes;

    assert!(!uses_builtin_font(&nodes[0]));
    assert!(uses_builtin_font(&nodes[1]));
}
