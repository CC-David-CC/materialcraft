use materialcraft_core::{Graph, Package, Value};

#[test]
fn grayscale_image_defaults_are_scalar_in_sbs() {
    let mut package = Package::new("Grayscale defaults");
    let mut graph = Graph::new("defaults");
    graph.add_node("input_grayscale", [0.0, 0.0]);
    let colored = graph.add_node("input_grayscale", [0.0, 100.0]);
    graph.node_mut(colored).unwrap().params.insert("default".into(), Value::Color([0.25, 0.5, 0.75, 0.125]));
    package.graphs.push(graph);

    let bytes = materialcraft_formats::sbs::write_sbs(&package).unwrap();
    let text = String::from_utf8(bytes).unwrap();
    let document = roxmltree::Document::parse(&text).unwrap();
    let defaults: Vec<_> = document
        .descendants()
        .filter(|node| node.has_tag_name("paraminput"))
        .map(|node| {
            let default = node.children().find(|node| node.has_tag_name("defaultValue")).unwrap();
            let constant = default.children().find(roxmltree::Node::is_element).unwrap();
            (constant.tag_name().name().to_string(), constant.attribute("v").unwrap().to_string())
        })
        .collect();

    assert_eq!(defaults, vec![("constantValueFloat1".into(), "0".into()), ("constantValueFloat1".into(), "0.25".into())]);
}

#[test]
fn color_image_defaults_keep_alpha_and_hidden_rgb_on_reopen() {
    let mut package = Package::new("Image defaults");
    let mut graph = Graph::new("defaults");
    graph.add_node("input_color", [0.0; 2]);
    for (index, rgba) in [[0.2, 0.4, 1.25, 0.0], [0.1, 0.3, 0.6, 0.375]].into_iter().enumerate() {
        let node = graph.add_node("input_color", [0.0, 100.0 * (index + 1) as f32]);
        graph.node_mut(node).unwrap().params.insert("default".into(), Value::Color(rgba));
    }
    package.graphs.push(graph);
    let bytes = materialcraft_formats::sbs::write_sbs(&package).unwrap();
    let saved = materialcraft_formats::sbs::read_sbs(&bytes, "defaults.sbs", &|_| None).unwrap().pkg;
    let colors: Vec<_> = saved.graphs[0].nodes.iter().map(|n| n.params["default"].as_vec4().unwrap()).collect();

    assert_eq!(colors, [[0.0; 4], [0.2, 0.4, 1.25, 0.0], [0.1, 0.3, 0.6, 0.375]]);
}
