use super::*;
use materialcraft_core::Value;
use materialcraft_nodes::atomic::MaterialImage;

#[test]
#[ignore = "requires an admitted compute adapter"]
fn text_draws_capsules_over_constant_and_resident_backgrounds() {
    let executor = NativeFilters::new(true, None);
    let definition = find("text").unwrap();
    let variables = BTreeMap::new();
    for format in [OutputFormat::U8, OutputFormat::U16] {
        let field = |kind| {
            output_precision::apply(
                Image::generate(64, 32, kind, |x, y| {
                    let v = ((x * 1777 + y * 3519) % 65536) as f32 / 65535.0;
                    [v, 1.0 - v, 0.5 * v, v * 0.7]
                }),
                format,
            )
        };
        for (text, tile, color, source) in [
            ("i.A", false, false, None),
            ("Vj\\n!", true, true, Some(field(Kind::Color))),
            ("A?", false, false, Some(field(Kind::Gray))),
            ("", false, true, Some(field(Kind::Gray))),
            (".", true, true, None),
            ("/", true, false, None),
        ] {
            let params = resolve_params(
                definition,
                &BTreeMap::from([
                    ("text".into(), Value::Text(text.into())),
                    ("fontdata".into(), Value::Text(materialcraft_nodes::atomic::BUILTIN_STROKE_FONT.into())),
                    ("color_mode".into(), Value::Bool(color)),
                    ("background".into(), Value::Color([0.25, 0.5, 0.75, 0.375])),
                    ("position".into(), Value::Float2(if tile { [0.49, -0.46] } else { [0.0; 2] })),
                    ("matrix".into(), Value::Float4(if text == "/" { [0.025, 0.0, 0.0, 0.025] } else { [0.875, 0.25, -0.375, 1.0] })),
                ]),
            );
            let inputs = [source];
            let context = CookContext {
                w: 128,
                h: 64,
                seed: 1,
                format,
                tile,
                inputs: &inputs,
                input_formats: &[format],
                params: &params,
                resource: &|_| None,
                vars: &variables,
            };
            let reference = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
            let resident = inputs[0].as_ref().map(|image| {
                let sources = [Some(MaterialInput::Host(image))];
                let (plane, _) = executor.material_pass(&MaterialPass::Copy, &sources, [64, 32], image.kind(), format, None).unwrap();
                MaterialImage::new([64, 32], image.kind(), format, plane, || None)
            });
            let sources = [resident.as_ref().map(MaterialInput::Device)];
            let (kind, plane, stats) = MaterialPass::execute("text", &context, &sources, &executor, None).unwrap();

            assert_eq!(kind, reference.kind());
            assert_eq!(stats.readback_bytes, 0);
            if !text.is_empty() {
                assert!(stats.input_upload_bytes > 0, "missing stroke upload for {text}");
            }
            assert!(resident.as_ref().is_none_or(|image| image.ready_host().is_none()));
            let actual = plane.download().unwrap();
            let scale = if format == OutputFormat::U8 { 255.0 } else { 65535.0 };
            let delta = actual.data().iter().zip(reference.data()).map(|(a, b)| (a - b).abs() * scale).fold(0.0, f32::max);

            assert!(delta <= 1.01, "{text:?} {format:?} differs by {delta} levels");
        }
    }
}
