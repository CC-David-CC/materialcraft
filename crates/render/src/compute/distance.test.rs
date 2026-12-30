use super::*;
use materialcraft_core::Value;
use materialcraft_nodes::atomic::MaterialImage;

#[test]
#[ignore = "requires an admitted compute adapter"]
fn distance_preserves_sites_across_ties_wrapping_and_rectangular_jumps() {
    let executor = NativeFilters::new(true, None);
    let definition = find("distance").unwrap();
    let mut cases = vec![
        ([32, 32], vec![[19, 20], [20, 19], [1, 10]], 256.0, false),
        ([64, 16], vec![[60, 2], [14, 13]], 177.5, true),
        ([32, 64], vec![[7, 59], [8, 31], [12, 37]], 129.5, true),
        ([16, 8], vec![], 32.0, true),
        ([16, 8], vec![[7, 3]], 0.0, true),
        ([16, 8], vec![[7, 3]], 1.0, true),
    ];
    cases.push(([8, 8], (0..64).map(|i| [i % 8, i / 8]).collect(), 23.0, true));
    for (size @ [w, h], sites, distance, combine) in cases {
        let mask = Image::gray(w, h, |x, y| if sites.contains(&[x, y]) { 1.0 } else { 0.0 }).with_integer_sampling(true);
        let upload = |image: &Image| {
            let input = [Some(MaterialInput::Host(image))];
            let (plane, _) = executor.material_pass(&MaterialPass::Copy, &input, size, image.kind(), OutputFormat::U16, None).unwrap();
            MaterialImage::new(size, image.kind(), OutputFormat::U16, plane, || None)
        };
        let resident_mask = upload(&mask);
        for (metric, tiling, ratio, source_kind) in [
            (0, 0, 0, Some(Kind::Gray)),
            (0, 1, 1, Some(Kind::Color)),
            (0, 2, 0, None),
            (0, 3, 1, Some(Kind::Gray)),
            (1, 3, 0, Some(Kind::Color)),
            (2, 3, 0, Some(Kind::Gray)),
        ] {
            // Distinct colors identify the winning site independently of the attenuation
            let source = source_kind.map(|kind| {
                output_precision::apply(
                    Image::generate(w, h, kind, |x, y| [(x + y * w) as f32 / (w * h) as f32, x as f32 / w as f32, y as f32 / h as f32, 0.73]),
                    OutputFormat::U16,
                )
            });
            let resident_source = source.as_ref().map(upload);
            let images = [Some(mask.clone()), source];
            let inputs = [Some(MaterialInput::Device(&resident_mask)), resident_source.as_ref().map(MaterialInput::Device)];
            let vars = BTreeMap::from([("$tiling".into(), Value::Int(tiling)), ("$pixelratio".into(), Value::Int(ratio))]);
            let params = resolve_params(
                definition,
                &BTreeMap::from([
                    ("distance".into(), Value::Float(distance)),
                    ("metric".into(), Value::Enum(metric)),
                    ("color_mode".into(), Value::Bool(source_kind == Some(Kind::Color))),
                    ("combine".into(), Value::Bool(combine)),
                ]),
            );
            for format in [OutputFormat::U8, OutputFormat::U16] {
                let context = CookContext {
                    w,
                    h,
                    seed: 0,
                    format,
                    tile: true,
                    inputs: &images,
                    input_formats: &[OutputFormat::U16; 2],
                    params: &params,
                    vars: &vars,
                    resource: &|_| None,
                };
                let expected = output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);

                let (kind, plane, stats) = MaterialPass::execute("distance", &context, &inputs, &executor, None)
                    .unwrap_or_else(|| panic!("device declined distance {distance} {size:?} {metric} {tiling}"));

                assert_eq!((stats.input_upload_bytes, stats.readback_bytes), (0, 0));
                assert!(stats.dispatches > 1);
                assert!(resident_mask.ready_host().is_none());
                assert!(resident_source.as_ref().is_none_or(|image| image.ready_host().is_none()));
                let actual = plane.download().unwrap();
                assert_eq!(kind, expected.kind());
                assert_eq!(actual.data().len(), expected.data().len());
                for (i, (actual, expected)) in actual.data().iter().zip(expected.data()).enumerate() {
                    assert_eq!(actual, expected, "{format:?} {size:?} distance {distance} metric {metric} tiling {tiling} sample {i}");
                }
            }
        }
    }
}
