//! The app's own icon set: the glyphs the app shows that the framework catalog has no meaning for. Each is Phosphor's
//! SVG (MIT, `assets/icons/phosphor/LICENSE.txt`), named by its Phosphor file name, which no catalog meaning uses, so
//! none is refused at registration; the few Phosphor has no drawing for are our own.

mod sign_glyph;

use craft_ui::primitives::{AppIcons, register_app_icons};
pub(crate) use sign_glyph::{add_icon, zoom_icon};

/// The icons of the set, each its name and the SVG compiled into the binary: Phosphor's, then our own.
macro_rules! icons {
    ([$($name:literal),* $(,)?], [$($own:literal),* $(,)?]) => {
        &[
            $(($name, include_bytes!(concat!("../../../assets/icons/phosphor/", $name, ".svg"))),)*
            $(($own, include_bytes!(concat!("../../../assets/icons/", $own, ".svg"))),)*
        ]
    };
}

/// The app's icons, drawn as drawn (Phosphor is a fill set).
pub(crate) static APP_ICONS: AppIcons = AppIcons::new(
    "materialcraft",
    None,
    icons!(
        [
            "flow-arrow",
            "function",
            "dice-five",
            "checkerboard",
            "circle-half-tilt",
            "bounding-box",
            "sphere",
            "cursor-click",
            "wrench",
            "cube-transparent",
            "cloud-rain",
            "toolbox",
            "path",
            "math-operations",
            "wave-sine",
            "globe-hemisphere-west",
            "hash",
            "dot-outline",
            "sign-in",
            "tree-structure",
            "equals",
            "tree-view",
            "video-camera",
            "lightbulb",
            "sun-horizon",
            "mountains",
            "vector-three",
            "lightbulb-filament",
            "package",
            "corners-out",
            "columns",
            "rows",
            "map-pin",
            "shuffle",
            "wind",
            "arrows-out-line-horizontal",
            "code",
            "waves",
            "sign-out",
            "minus-circle",
            "plus-circle",
            "person-simple",
            "arrows-out-cardinal",
            "intersect-square",
            // The graph toolbar's solid and bold weights
            "checkerboard-fill",
            "wave-sine-bold",
            "squares-four-fill",
            "shuffle-bold",
            "drop-half-fill",
            "subtract-square-fill",
            "chart-line-bold",
            "circle-half-tilt-fill",
            "gradient-bold",
            "arrow-square-down-fill",
            "waves-bold",
            "arrow-square-up-right-bold",
            "bounding-box-bold",
            "sphere-fill",
            "image-bold",
            "text-a-underline-bold",
            "bezier-curve-fill",
            "paint-bucket-fill",
            "stamp-fill",
            "drop-fill",
            "wind-bold",
            "triangle-fill",
            "ruler-bold",
            "palette-fill",
            "circle-half-fill",
            "hash-bold",
            "sign-out-bold",
            "corners-out-bold",
            "camera-fill",
            "info-bold",
            "flow-arrow-bold",
            "tree-structure-fill",
            "resize-fill",
            "line-segment-bold",
            "timer-bold",
            "wrench-fill",
            "image-square-fill",
            "broom-fill",
            "hash-straight-bold",
            "funnel-fill",
            "list-bold",
            "caret-down-bold",
            // The 3D view's tool strip, bars and title buttons: solid and bold weights
            "tree-view-fill",
            "cursor-fill",
            "video-camera-fill",
            "image-fill",
            "lightbulb-fill",
            "gear-bold",
            "gradient-fill",
            "subtract-fill",
            "seal-bold",
            "vector-three-bold",
            "chart-bar-fill",
            "caret-double-right-bold",
            "stack-fill",
            "picture-in-picture-bold",
            "selection-all-bold",
            // The 2D view's bars
            "floppy-disk-fill",
            "copy-fill",
            "grid-nine-fill",
        ],
        [
            "ball-on-ground",
            "wire-quad",
            "boxed-cube",
            "clear-cube",
            "floor-grid",
            "color-layers",
            "background-image",
            "output-pick",
            "info-italic",
            "histogram",
            "checker-swatch",
            "rgb-bars",
            "monitor-rgb",
            "physical-size",
            "fit-square",
            "zoom-out-dot",
            "zoom-in-dot",
            "lock-small",
            "lock-small-open"
        ]
    ),
);

/// The icons drawn for MaterialCraft itself, where Phosphor has none.
static OWN_ICONS: AppIcons = AppIcons::new("materialcraft-own", None, &[("zoom-one", include_bytes!("../../../assets/icons/zoom-one.svg"))]);

/// Original, monochrome artwork. Node backgrounds and ink resolve independently at the point of use.
macro_rules! glyphs {
    ($folder:literal, $($id:literal),+ $(,)?) => {
        AppIcons::new(concat!("materialcraft-", $folder), None, &[
            $(($id, include_bytes!(concat!("../../../assets/icons/", $folder, "/", $id, ".svg"))),)+
        ])
    };
}

static MATERIAL: AppIcons = glyphs!(
    "material",
    "mc-node-bitmap",
    "mc-node-blend",
    "mc-node-blur",
    "mc-node-channels-shuffle",
    "mc-node-curve",
    "mc-node-directional-blur",
    "mc-node-directional-warp",
    "mc-node-distance",
    "mc-node-emboss",
    "mc-node-fx-map",
    "mc-node-gradient-dynamic",
    "mc-node-gradient-map",
    "mc-node-grayscale-conversion",
    "mc-node-hsl",
    "mc-node-input-color",
    "mc-node-input-grayscale",
    "mc-node-input-value",
    "mc-node-levels",
    "mc-node-normal",
    "mc-node-output",
    "mc-node-pixel-processor",
    "mc-node-sharpen",
    "mc-node-svg",
    "mc-node-text",
    "mc-node-transformation",
    "mc-node-uniform",
    "mc-node-value-processor",
    "mc-node-warp",
);

// Operations that differ only by their type or arity can share the same monochrome geometry.
macro_rules! operations {
    ($($($op:literal)|+ => $id:literal),+ $(,)?) => {
        static FUNCTIONS: AppIcons = glyphs!("functions", $($id,)+ "mc-op-quadrant", "mc-op-switch");

        pub(crate) fn operation(operation: &str) -> Option<&'static str> {
            match operation {
                $($($op)|+ => Some($id),)+
                _ => None,
            }
        }
    };
}

operations! {
    "const_float1" | "const_float2" | "const_float3" | "const_float4" => "mc-op-const-float1",
    "const_int1" | "const_int2" | "const_int3" | "const_int4" => "mc-op-const-int1",
    "const_bool" => "mc-op-const-bool",
    "const_string" => "mc-op-const-string",
    "vector2" | "ivector2" => "mc-op-vector2",
    "vector3" | "ivector3" => "mc-op-vector3",
    "vector4" | "ivector4" => "mc-op-vector4",
    "swizzle1" | "iswizzle1" => "mc-op-swizzle1",
    "swizzle2" | "iswizzle2" => "mc-op-swizzle2",
    "swizzle3" | "iswizzle3" => "mc-op-swizzle3",
    "swizzle4" | "iswizzle4" => "mc-op-swizzle4",
    "set" => "mc-op-set",
    "get_float1" | "get_float2" | "get_float3" | "get_float4" => "mc-op-get-float1",
    "get_integer1" | "get_integer2" | "get_integer3" | "get_integer4" => "mc-op-get-integer1",
    "get_bool" => "mc-op-get-bool",
    "get_string" => "mc-op-get-string",
    "isdefined" => "mc-op-isdefined",
    "samplelum" => "mc-op-samplelum",
    "samplecol" => "mc-op-samplecol",
    "tofloat" | "toint1" => "mc-op-tofloat",
    "tofloat2" | "toint2" => "mc-op-tofloat2",
    "tofloat3" | "toint3" => "mc-op-tofloat3",
    "tofloat4" | "toint4" => "mc-op-tofloat4",
    "add" => "mc-op-add",
    "sub" => "mc-op-sub",
    "mul" | "mulscalar" => "mc-op-mul",
    "div" => "mc-op-div",
    "neg" => "mc-op-neg",
    "mod" => "mc-op-mod",
    "dot" => "mc-op-dot",
    "and" => "mc-op-and",
    "or" => "mc-op-or",
    "not" => "mc-op-not",
    "eq" => "mc-op-eq",
    "noteq" => "mc-op-noteq",
    "gt" => "mc-op-gt",
    "gteq" => "mc-op-gteq",
    "lr" => "mc-op-lr",
    "lreq" => "mc-op-lreq",
    "abs" => "mc-op-abs",
    "floor" => "mc-op-floor",
    "ceil" => "mc-op-ceil",
    "cos" => "mc-op-cos",
    "sin" => "mc-op-sin",
    "tan" => "mc-op-tan",
    "atan2" => "mc-op-atan2",
    "cartesian" => "mc-op-cartesian",
    "sqrt" => "mc-op-sqrt",
    "log" => "mc-op-log",
    "exp" => "mc-op-exp",
    "log2" => "mc-op-log2",
    "pow2" => "mc-op-pow2",
    "pow" => "mc-op-pow",
    "lerp" => "mc-op-lerp",
    "min" => "mc-op-min",
    "max" => "mc-op-max",
    "rand" => "mc-op-rand",
    "sequence" => "mc-op-sequence",
    "ifelse" => "mc-op-ifelse",
    "while" => "mc-op-while",
}

static CONTROLS: AppIcons = glyphs!(
    "controls",
    "mc-absolute",
    "mc-absolute-action",
    "mc-align-bottom",
    "mc-align-center",
    "mc-align-left",
    "mc-align-middle",
    "mc-align-right",
    "mc-align-top",
    "mc-alignment",
    "mc-axis",
    "mc-background",
    "mc-broom",
    "mc-camera",
    "mc-camera-c",
    "mc-chain",
    "mc-checker",
    "mc-chevron",
    "mc-close",
    "mc-comment",
    "mc-constant-color",
    "mc-copy",
    "mc-cube",
    "mc-display",
    "mc-distribute-horizontal",
    "mc-distribute-vertical",
    "mc-doc",
    "mc-dock",
    "mc-dot",
    "mc-edit-graph",
    "mc-empty-color",
    "mc-expose-color",
    "mc-filter",
    "mc-float",
    "mc-flow",
    "mc-focus",
    "mc-folder",
    "mc-frame",
    "mc-function",
    "mc-function-graph",
    "mc-gear",
    "mc-graph",
    "mc-grid",
    "mc-histogram",
    "mc-info",
    "mc-inherit",
    "mc-input-mode",
    "mc-input-mode-action",
    "mc-layers",
    "mc-light",
    "mc-link-mode",
    "mc-lock",
    "mc-maximize",
    "mc-menu",
    "mc-navigation-marker",
    "mc-new",
    "mc-new-function",
    "mc-new-package",
    "mc-one",
    "mc-overflow",
    "mc-parent",
    "mc-picker",
    "mc-pin",
    "mc-plus",
    "mc-redo",
    "mc-reset-color",
    "mc-rgb",
    "mc-save",
    "mc-selection",
    "mc-shuffle",
    "mc-star",
    "mc-timing",
    "mc-tree",
    "mc-undo",
    "mc-unlink",
    "mc-unlock",
    "mc-warning",
    "mc-wireframe",
    "mc-world",
    "mc-wrench",
);

/// The same two link states on graph, node, export and draft dimensions.
pub(crate) fn link_toggle<'a>(label: &str, linked: craft_ui::contract::Bind<'a, bool>) -> craft_ui::buttons::ToggleButton<'a> {
    craft_ui::text::link_toggle(label.to_owned(), linked).icon(craft_behavior::IconId::new("mc-unlink")).on_icon(craft_behavior::IconId::new("mc-chain"))
}

/// Registers the app's icons once, before the first pass.
pub(crate) fn register() {
    register_app_icons(&APP_ICONS);
    register_app_icons(&OWN_ICONS);
    register_app_icons(&MATERIAL);
    register_app_icons(&FUNCTIONS);
    register_app_icons(&CONTROLS);
}
