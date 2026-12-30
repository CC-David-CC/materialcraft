use materialcraft_geom::view::{DiagnosticMode, Shader};

use super::Settings;

/// How shaded values become display values
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Output {
    /// Scene light: exposed and tone mapped
    Lit,
    /// A color shown as it is: encoded for display, nothing else
    Color,
    /// Data shown as numbers: 0 is black and 1 is white
    Data,
    /// Different transforms share a frame. Composite in linear display space.
    Mixed,
}

impl Output {
    fn shader(shader: Shader) -> Self {
        match shader {
            Shader::MeshInfo => Self::Data,
            Shader::Unlit => Self::Color,
            _ => Self::Lit,
        }
    }

    pub(crate) fn of(settings: &Settings) -> Self {
        if settings.alpha_view || settings.diagnostic.shows_data() {
            return Self::Data;
        }

        if settings.diagnostic != DiagnosticMode::None {
            return Self::Color;
        }

        let default = Self::shader(settings.look.shader);
        if settings.materials.assigned().any(|look| Self::shader(look.shader) != default) {
            return Self::Mixed;
        }

        default
    }
}
