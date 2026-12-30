use super::*;

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_sparse_quadrants_preserve_wrapped_parent_and_leaf_order() {
    super::super::logs();
    let gpu = NativeFilters::new(true, None);
    let mut pattern = overlapping_quadrants(8);
    let mut params = pattern.nodes[7].parameters.clone();
    params.remove("frameoffset");
    params.insert("patterntype".into(), Value::Int(4));
    params.insert("patternsize".into(), Value::Float2([2.0; 2]));
    for node in &mut pattern.nodes[2..] {
        node.parameters = params.clone();
    }

    // Keep twelve of each subtree's 32 leaf columns. The resulting copy
    // batches split inside subtrees, with additional wraps at the image edges
    let mut opacity = FunctionGraph::default();
    let pos = opacity.add("get_float2", &[], Some(Value::Text("$pos".into())));
    let x = opacity.add("swizzle1", &[pos], Some(Value::Int(0)));
    let groups = opacity.add_constant(Value::Float(8.0));
    let scaled = opacity.add("mul", &[x, groups], None);
    let group = opacity.add("floor", &[scaled], None);
    let local = opacity.add("sub", &[scaled, group], None);
    let fraction = opacity.add_constant(Value::Float(0.375));
    let visible = opacity.add("lr", &[local, fraction], None);
    let on = opacity.add_constant(Value::Float(0.7));
    let off = opacity.add_constant(Value::Float(0.0));
    opacity.output = Some(opacity.add("ifelse", &[visible, on, off], None));
    pattern.nodes[8].parameters.insert("opacity".into(), Value::Function(Box::new(opacity)));

    check(&gpu, pattern, OutputFormat::F32, [256, 256]);
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn resident_clouds_2_sparse_quadrants_match_cpu() {
    super::super::logs();
    let gpu = NativeFilters::new(true, None);
    // Isolate FX Map #5 from assets/sbs/clouds_2.sbs. Only the last split skips children.
    let mut pattern = overlapping_quadrants(8);
    pattern.nodes[7].children[1] = None;
    pattern.nodes[7].children[3] = None;
    for (depth, radius) in (3..=8).zip([0.25, 0.125, 0.0625, 0.03125, 0.015625, 0.0078]) {
        let mut offset = FunctionGraph::default();
        let distance = offset.add_constant(Value::Float(radius));
        // The source uses exactly 628 hundredths of a radian for the angular range.
        let angle = offset.add_constant(Value::Float(628.0 / 100.0));
        let rho = offset.add("rand", &[distance], None);
        let theta = offset.add("rand", &[angle], None);
        offset.output = Some(offset.add("cartesian", &[rho, theta], None));
        let mut rotation = FunctionGraph::default();
        let unit = rotation.add_constant(Value::Float(1.0));
        rotation.output = Some(rotation.add("rand", &[unit], None));
        let opacity = FunctionGraph::constant(Value::Float(if depth < 7 { -1.0 } else { 1.0 }));
        pattern.nodes[depth].parameters = BTreeMap::from([
            ("patterntype".into(), Value::Int(if depth < 7 { 0 } else { 8 })),
            ("patternsize".into(), Value::Float2([5.0, 1.0])),
            ("patternrotation".into(), Value::Function(Box::new(rotation))),
            ("branchoffset".into(), Value::Function(Box::new(offset))),
            ("opacity".into(), Value::Function(Box::new(opacity))),
        ]);
    }

    let definition = find("fx_map").unwrap();
    let params = resolve_params(
        definition,
        &BTreeMap::from([
            ("pattern".into(), Value::PatternGraph(Box::new(pattern))),
            ("color_mode".into(), Value::Bool(false)),
            ("opacity".into(), Value::Float(0.44)),
            ("roughness".into(), Value::Float(0.66)),
        ]),
    );
    let vars = BTreeMap::new();
    let format = OutputFormat::U16;
    // A wide output exercises sharing a stamp list between adjacent workgroups.
    let context =
        CookContext { w: 4096, h: 256, seed: 17, format, tile: true, inputs: &[], input_formats: &[], params: &params, vars: &vars, resource: &|_| None };
    let reference = materialcraft_nodes::output_precision::apply((definition.cook)(&context).unwrap().remove(0), format);
    let (output, _, stats) = cook_with_material_inputs(&context, &[], false, format, &[], Some(&gpu), None).unwrap();
    let ComputedImage::Device(plane) = output else { panic!("expected GPU raster") };
    let bytes = stats.unwrap().readback_bytes;
    assert!(bytes < std::mem::size_of::<[u32; TRAVERSAL_WORDS]>() as u64, "expected resident traversal, read back {bytes} bytes");
    let actual = plane.download().unwrap();
    assert!(reference.data().windows(2).any(|pair| pair[0] != pair[1]));
    assert_eq!(actual.data().len(), reference.data().len());
    for (index, (a, b)) in actual.data().iter().zip(reference.data()).enumerate() {
        assert_eq!(a.to_bits(), b.to_bits(), "pixel {index}, resident {a}, CPU {b}");
    }
}
