choice! {
    /// How rendered light becomes display colors
    ColorSpace {
        Srgb => "srgb", "sRGB (default)";
        Aces => "aces", "ACES sRGB";
    }
}

#[test]
fn only_the_initial_view_color_space_is_labelled_as_default() {
    let initial = super::View3d::default().color_space;
    for &space in ColorSpace::ALL {
        assert_eq!(space.label().ends_with(" (default)"), space == initial, "{}", space.id());
    }
}
