//! What the 3D view shows and how: the scene, camera, lights, environment, display options,
//! material model and renderer settings. Plain data, so the engine keeps it in the session and
//! the renderer reads it without either depending on the other.

#[macro_use]
mod choice;

mod ambient_light;
mod background;
mod color_space;
mod diagnostic_mode;
mod height_technique;
mod material_parameter;
mod material_value;
mod mesh_info;
mod parameter_kind;
mod point_light;
mod projection;
mod render_resolution;
mod scene_material;
mod shader;
mod view3d;
mod view_channels;

fn opaque(alpha: &f32) -> bool {
    *alpha == 1.0
}

/// Stable scene IDs and the exact names of the bundled HDR panoramas.
pub const ENVIRONMENTS: &[(&str, &str)] = &[
    ("studio", "brown_photostudio_02_1k.exr"),
    ("sunset", "spiaggia_di_mondello_1k.exr"),
    ("overcast", "monochrome_studio_02_1k.exr"),
    ("night", "metro_noord_1k.exr"),
];

/// Resolve a saved scene ID or the filename shown in the environment picker.
pub fn environment_asset(name: &str) -> Option<(&'static str, &'static str)> {
    ENVIRONMENTS.iter().copied().find(|(id, file)| name == *id || name == *file)
}

pub use ambient_light::AmbientLight;
pub use background::Background;
pub use color_space::ColorSpace;
pub use diagnostic_mode::DiagnosticMode;
pub use height_technique::HeightTechnique;
pub use material_parameter::{MaterialParameter, PARAMETERS};
pub use material_value::MaterialValue;
pub use mesh_info::MeshInfo;
pub use parameter_kind::ParameterKind;
pub use point_light::PointLight;
pub use projection::Projection;
pub use render_resolution::RenderResolution;
pub use scene_material::SceneMaterial;
pub use shader::Shader;
pub use view_channels::ViewChannels;
pub use view3d::{UNITS_PER_MESH_UNIT, View3d};
