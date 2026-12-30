use materialcraft_core::Value;
use materialcraft_formats::sbs::{read_sbs, write_sbs};

#[test]
fn a_blend_cropping_area_survives_a_round_trip_without_warnings() {
    let xml = br#"<package><content><graph><identifier v="Crop"/><compNodes><compNode><uid v="1"/>
        <compImplementation><compFilter><filter v="blend"/><parameters>
        <parameter><name v="maskrectangle"/><relativeTo v="0"/><paramValue><constantValueFloat4 v="0.25 0.75 0 0.5"/></paramValue></parameter>
        </parameters></compFilter></compImplementation></compNode></compNodes></graph></content></package>"#;
    let read = read_sbs(xml, "crop.sbs", &|_| None).unwrap();

    assert!(read.warnings.is_empty(), "{:?}", read.warnings);
    let area = read.pkg.graphs[0].nodes[0].params.get("crop").and_then(Value::as_vec4);

    assert_eq!(area, Some([0.25, 0.75, 0.0, 0.5]));

    let saved = write_sbs(&read.pkg).unwrap();
    let reopened = read_sbs(&saved, "saved.sbs", &|_| None).unwrap();

    assert_eq!(reopened.pkg.graphs[0].nodes[0].params.get("crop").and_then(Value::as_vec4), area);
}
