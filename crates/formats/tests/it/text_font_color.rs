use materialcraft_core::Value;
use materialcraft_formats::sbs::{read_sbs, write_sbs};

#[test]
fn a_text_font_color_survives_a_round_trip_without_warnings() {
    let xml = br#"<package><content><graph><identifier v="Label"/><compNodes><compNode><uid v="1"/>
        <compImplementation><compFilter><filter v="text"/><parameters>
        <parameter><name v="colorswitch"/><relativeTo v="0"/><paramValue><constantValueBool v="1"/></paramValue></parameter>
        <parameter><name v="frontcolor"/><relativeTo v="0"/><paramValue><constantValueFloat4 v="1 0 0 1"/></paramValue></parameter>
        </parameters></compFilter></compImplementation></compNode></compNodes></graph></content></package>"#;
    let read = read_sbs(xml, "label.sbs", &|_| None).unwrap();

    assert!(read.warnings.is_empty(), "{:?}", read.warnings);
    let color = read.pkg.graphs[0].nodes[0].params.get("font_color").and_then(Value::as_vec4);

    assert_eq!(color, Some([1.0, 0.0, 0.0, 1.0]));

    let saved = write_sbs(&read.pkg).unwrap();
    let reopened = read_sbs(&saved, "saved.sbs", &|_| None).unwrap();

    assert_eq!(reopened.pkg.graphs[0].nodes[0].params.get("font_color").and_then(Value::as_vec4), color);
}
