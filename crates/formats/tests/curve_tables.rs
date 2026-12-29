use craft_texture::Image;
use materialcraft_core::{OutputFormat, Value};
use materialcraft_formats::sbs::{read_sbs, write_sbs};
use materialcraft_nodes::{CookContext, find, resolve_params};
use std::collections::BTreeMap;

fn curve_package(cells: impl IntoIterator<Item = String>) -> String {
    let cells: String = cells.into_iter().collect();
    format!(
        r#"<package><content><graph><identifier v="Tone"/><compNodes><compNode><uid v="1"/><compImplementation><compFilter><filter v="curve"/>
        <paramsArrays><paramsArray><name v="curveluminance"/><paramsArrayCells>{cells}</paramsArrayCells></paramsArray></paramsArrays>
        </compFilter></compImplementation></compNode></compNodes></graph></content></package>"#
    )
}

fn cell(position: [f32; 2], left: [f32; 2], right: [f32; 2], flags: [bool; 3]) -> String {
    let mut parameters = String::new();
    for (name, [x, y]) in [("position", position), ("left", left), ("right", right)] {
        parameters.push_str(&format!(r#"<parameter><name v="{name}"/><paramValue><constantValueFloat2 v="{x} {y}"/></paramValue></parameter>"#));
    }
    for (name, flag) in ["isLeftBroken", "isRightBroken", "isLocked"].into_iter().zip(flags) {
        parameters.push_str(&format!(r#"<parameter><name v="{name}"/><paramValue><constantValueBool v="{}"/></paramValue></parameter>"#, u8::from(flag)));
    }
    format!("<paramsArrayCell><parameters>{parameters}</parameters></paramsArrayCell>")
}

#[test]
fn curve_tables_preserve_dormant_handles_and_their_flags_on_save() {
    let xml = curve_package([
        cell([0.0, 0.0625], [0.0, 0.0625], [0.1875, -0.25], [false, true, true]),
        cell([1.0, 0.8125], [0.578125, 0.9375], [1.0, 0.8125], [false; 3]),
    ]);
    let mut bytes = xml.into_bytes();
    for _ in 0..2 {
        let package = read_sbs(&bytes, "curve.sbs", &|_| None).unwrap().pkg;
        let Value::Curve(curve) = &package.graphs[0].nodes[0].params["curve"] else { panic!("missing curve") };
        assert_eq!(curve.points[0].right, Some([0.1875, -0.25]));
        assert_eq!(curve.segment(0).unwrap(), [[0.0, 0.0625], [0.0, 0.0625], [0.578125, 0.9375], [1.0, 0.8125]]);
        bytes = write_sbs(&package).unwrap();
        let doc = roxmltree::Document::parse(std::str::from_utf8(&bytes).unwrap()).unwrap();
        let flags: Vec<_> = doc
            .descendants()
            .filter(|n| n.has_tag_name("constantValueBool"))
            .filter_map(|n| {
                let name = n.parent()?.parent()?.children().find(|c| c.has_tag_name("name"))?.attribute("v")?;
                matches!(name, "isLeftBroken" | "isRightBroken" | "isLocked").then_some((name, n.attribute("v")?))
            })
            .collect();
        assert_eq!(flags, [("isLeftBroken", "0"), ("isRightBroken", "1"), ("isLocked", "1"), ("isLeftBroken", "0"), ("isRightBroken", "0"), ("isLocked", "0")]);
    }
}

#[test]
fn curve_points_with_signed_zero_keep_their_order_after_save_and_reopen() {
    let points = [[0.0, 0.25], [-0.0, 0.75]];
    let xml = curve_package(points.map(|point| cell(point, point, point, [false; 3])));
    let package = read_sbs(xml.as_bytes(), "curve.sbs", &|_| None).unwrap().pkg;
    let saved = write_sbs(&package).unwrap();
    let reopened = read_sbs(&saved, "curve.sbs", &|_| None).unwrap().pkg;

    let Value::Curve(curve) = &reopened.graphs[0].nodes[0].params["curve"] else { panic!("missing curve") };
    assert_eq!(curve.points.iter().map(|point| [point.x.to_bits(), point.y.to_bits()]).collect::<Vec<_>>(), points.map(|point| point.map(f32::to_bits)));
}

#[test]
fn curve_tables_sample_each_segment_even_when_anchors_share_a_texel() {
    let points = [[0.0, 0.75], [0.41031, 0.25], [0.41036, 1.125], [0.4104, -0.0625], [1.0, 0.875]];
    let xml = curve_package(points.map(|[x, y]| cell([x, y], [x - 0.03125, y], [x + 0.046875, y], [true, true, false])));
    let package = read_sbs(xml.as_bytes(), "curve.sbs", &|_| None).unwrap().pkg;
    let definition = find("curve").unwrap();
    let params = resolve_params(definition, &package.graphs[0].nodes[0].params);
    let values = [0x3ed2348d, 0x3ed2b4ad, 0x3ed334cd, 0x3e1779c3, 0x3e931d48];
    let inputs = [Some(Image::gray(5, 1, |x, _| f32::from_bits(values[x as usize])))];
    let vars = BTreeMap::new();
    let context = CookContext {
        w: 5,
        h: 1,
        seed: 0,
        format: OutputFormat::F32,
        input_formats: &[OutputFormat::F32],
        tile: true,
        inputs: &inputs,
        params: &params,
        resource: &|_| None,
        vars: &vars,
    };
    let image = (definition.cook)(&context).unwrap().remove(0);
    assert_eq!(image.data().iter().map(|x| x.to_bits()).collect::<Vec<_>>(), [0x3e800000, 0x41ad6dd8, 0xc27b1ba9, 0x3f11da69, 0x3eccba50]);
}

#[test]
fn sbs_repeat_addressing_wraps_the_texel_index_before_and_after_save() {
    for filter in ["curve", "gradient", "dyngradient"] {
        let xml = format!(
            r#"<package><content><graph><identifier v="Ramp"/><compNodes><compNode><uid v="1"/>
            <compImplementation><compFilter><filter v="{filter}"/><parameters>
            <parameter><name v="addressingrepeat"/><paramValue><constantValueBool v="1"/></paramValue></parameter>
            </parameters></compFilter></compImplementation></compNode></compNodes></graph></content></package>"#
        );
        let imported = read_sbs(xml.as_bytes(), "ramp.sbs", &|_| None).unwrap().pkg;
        let saved = write_sbs(&imported).unwrap();
        let reopened = read_sbs(&saved, "saved.sbs", &|_| None).unwrap().pkg;

        for (stage, package) in [("import", imported), ("reopen", reopened)] {
            let node = &package.graphs[0].nodes[0];
            let definition = find(&node.def).unwrap();
            let params = resolve_params(definition, &node.params);

            // A unit change in the driver spans the distance between the two endpoint centers
            // One full texture repeat is one additional texel beyond that distance
            let width = if filter == "dyngradient" { 4 } else { 1024 };
            let period = f64::from(width) / f64::from(width - 1);
            let drivers = [0.5, 1.5, 1.0, (1.5 - period) as f32, -0.5, (-0.5 + period) as f32];
            let samples = Image::gray(drivers.len() as u32, 1, |x, _| drivers[x as usize]);
            let ramp = (filter == "dyngradient").then(|| Image::gray(width, 1, |x, _| x as f32 / (width - 1) as f32));
            let context = CookContext {
                w: drivers.len() as u32,
                h: 1,
                seed: 0,
                format: OutputFormat::F32,
                input_formats: &[OutputFormat::F32; 2],
                tile: false,
                inputs: &[Some(samples), ramp],
                params: &params,
                resource: &|_| None,
                vars: &BTreeMap::new(),
            };

            let image = (definition.cook)(&context).unwrap().remove(0);
            let midpoint = image.get(0, 0, false)[0];
            let repeated = image.get(1, 0, false)[0];
            let end = image.get(2, 0, false)[0];

            assert!(midpoint < end, "{filter} {stage} must distinguish midpoint from end");
            assert!(repeated < midpoint && midpoint < image.get(4, 0, false)[0], "{filter} {stage} straddles the midpoint");
            assert_eq!(repeated, image.get(3, 0, false)[0], "{filter} {stage} positive repeat");
            assert_eq!(image.get(4, 0, false)[0], image.get(5, 0, false)[0], "{filter} {stage} negative repeat");
        }
    }
}

#[test]
fn automatic_handles_remain_automatic_and_oversized_tables_cannot_be_silently_truncated() {
    use materialcraft_core::{Curve, CurvePoint, Graph, Package};
    let mut graph = Graph::new("Automatic tangents");
    let id = graph.add_node("curve", [0.0; 2]);
    let mut curve = Curve::default();
    curve.points.insert(1, CurvePoint::new(0.4, 0.5));
    graph.node_mut(id).unwrap().params.insert("curve".into(), Value::Curve(curve.clone()));
    let mut package = Package::new("Curves");
    package.graphs.push(graph);
    let mut read = read_sbs(&write_sbs(&package).unwrap(), "curve.sbs", &|_| None).unwrap();
    let Value::Curve(restored) = read.pkg.graphs[0].nodes[0].params.get_mut("curve").unwrap() else { panic!("expected curve") };
    let before = restored.segment(0).unwrap();
    restored.points[1].x = 0.25;
    curve.points[1].x = 0.25;
    assert_ne!(restored.segment(0).unwrap()[1], before[1]);
    assert_eq!(restored.segment(0), curve.segment(0));
    restored.points.resize(4097, CurvePoint::new(1.0, 1.0));
    assert!(write_sbs(&read.pkg).is_err());
}
