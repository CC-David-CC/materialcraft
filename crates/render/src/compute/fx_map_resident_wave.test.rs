use super::*;

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_waves_keep_each_draws_frequency_across_wrapped_copies() {
    super::super::logs();
    let gpu = NativeFilters::new(true, None);
    for (depth, blend) in [(3, 1), (4, 0)] {
        let mut pattern = overlapping_quadrants(depth);
        let leaf = &mut pattern.nodes[depth].parameters;
        let mut variation = FunctionGraph::default();
        let range = variation.add_constant(Value::Float(1.0));
        variation.output = Some(variation.add("rand", &[range], None));
        leaf.insert("patternsuppl".into(), Value::Function(Box::new(variation)));
        leaf.insert("blendingmode".into(), Value::Int(blend));
        leaf.insert("patternsize".into(), Value::Float2([1.0, 10.0]));
        let params = resolve_params(
            find("fx_map").unwrap(),
            &BTreeMap::from([
                ("pattern".into(), Value::PatternGraph(Box::new(pattern))),
                ("color_mode".into(), Value::Bool(false)),
                ("opacity".into(), Value::Float(0.25)),
            ]),
        );
        let vars = BTreeMap::new();
        let format = OutputFormat::F32;
        let context =
            CookContext { w: 128, h: 64, seed: 17, format, tile: true, inputs: &[], input_formats: &[], params: &params, vars: &vars, resource: &|_| None };
        let render = |executor: &dyn BlurExecutor| {
            let (output, _, stats) = cook_with_material_inputs(&context, &[], false, format, &[], Some(executor), None).unwrap();
            let ComputedImage::Device(plane) = output else { panic!("expected GPU raster") };
            (plane.download().unwrap(), stats.unwrap().readback_bytes)
        };

        let (reference, host_bytes) = render(&HostPlanned(&gpu));
        let (actual, resident_bytes) = render(&gpu);

        // A shallow tree can have fewer traversal bytes than image bytes
        let record_bytes = std::mem::size_of::<[u32; TRAVERSAL_WORDS]>() as u64;
        assert!(resident_bytes < record_bytes && host_bytes > record_bytes, "depth {depth}, resident {resident_bytes}, host {host_bytes}");
        assert!(reference.data().windows(2).any(|pair| pair[0] != pair[1]));
        assert_eq!(actual.data().len(), reference.data().len());
        for (index, (a, b)) in actual.data().iter().zip(reference.data()).enumerate() {
            assert_eq!(a.to_bits(), b.to_bits(), "depth {depth}, pixel {index}, resident {a}, host {b}");
        }
    }
}
