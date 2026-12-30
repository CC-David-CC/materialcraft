/// The part of the 3D view the Properties panel shows
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Subject {
    Scene,
    Mesh,
    MaterialInput(&'static str),
    Ambient,
    Point(usize),
    Material,
    Lights,
    Camera,
    Environment,
    Renderer,
}

impl Subject {
    pub(crate) fn input_label(parameter: &materialcraft_engine::geom::view::MaterialParameter) -> Option<&'static str> {
        if let Some(usage) = parameter.usage {
            return Some(materialcraft_engine::core::MaterialChannel::from_id(usage).map_or(parameter.label, |channel| channel.label()));
        }
        (!parameter.graph_scalar_usages().is_empty()).then_some(parameter.label)
    }

    pub(crate) fn valid_input(self, view: &materialcraft_engine::View3d, slot: usize) -> bool {
        let Self::MaterialInput(id) = self else { return true };
        let shader = match slot {
            0 => view.shader,
            n => match view.materials.get(n - 1) {
                Some(material) => material.shader,
                None => return false,
            },
        };
        materialcraft_engine::geom::view::MaterialParameter::of(id).is_some_and(|p| Self::input_label(p).is_some() && p.applies_to(shader))
    }

    pub(crate) fn properties_label(self, app: &crate::MaterialCraftApp) -> &'static str {
        if self == Subject::Renderer { super::selected_renderer(app) } else { self.label() }
    }

    /// The English name in the panel's title; the UI translates it
    pub fn label(self) -> &'static str {
        match self {
            Subject::Scene => "Scene",
            Subject::Ambient => "Ambient Light",
            Subject::Point(0) => "Point Light 1",
            Subject::Point(_) => "Point Light 2",
            Subject::MaterialInput(id) => materialcraft_engine::geom::view::MaterialParameter::of(id).and_then(Self::input_label).unwrap_or("Material"),
            Subject::Mesh => "Mesh",
            Subject::Material => "Material",
            Subject::Lights => "Lights",
            Subject::Camera => "Camera",
            Subject::Environment => "Environment",
            Subject::Renderer => "Renderer",
        }
    }
}
