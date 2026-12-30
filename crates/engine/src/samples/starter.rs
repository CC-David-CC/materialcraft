//! The material catalog is ordered by model, with an independent category filter.
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Starter {
    #[serde(skip)]
    pub(super) archive: &'static [u8],
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub kind: &'static str,
    pub category: &'static str,
    pub section: &'static str,
    pub material_model: &'static str,
    pub graph_type: &'static str,
    pub aspect: Option<[u32; 2]>,
    pub capabilities: &'static [&'static str],
}

pub const SURFACES: &str = "Standard materials";
pub const LIGHTING: &str = "Environments";
pub const FILTERS: &str = "Filters and generators";
pub const ADVANCED: &str = "Advanced examples";
pub const SCANS: &str = "Scans";
pub const EMPTY: &str = "Empty";
pub const CATEGORIES: &[&str] = &[SURFACES, LIGHTING, FILTERS, ADVANCED, SCANS, EMPTY];

#[derive(Clone, Copy)]
struct Family {
    category: &'static str,
    section: &'static str,
    model: &'static str,
    class: &'static str,
    features: &'static [&'static str],
}

// Keep the catalog identifier and the bundled filename in lockstep.
macro_rules! source {
    ($id:literal) => {
        ($id, include_bytes!(concat!("../../../../assets/sbs/starters/", $id, ".mcraft")))
    };
}

impl Family {
    const fn entry(self, (id, archive): (&'static str, &'static [u8]), label: &'static str, description: &'static str) -> Starter {
        Starter {
            id,
            archive,
            label,
            description,
            kind: "material",
            category: self.category,
            section: self.section,
            material_model: self.model,
            graph_type: self.class,
            aspect: Some([1, 1]),
            capabilities: self.features,
        }
    }
}

const OPEN: Family = Family { category: SURFACES, section: "OpenPBR", model: "openPbr", class: "material", features: &["outputs", "normal"] };
const STANDARD: Family = Family { section: "Standard Material", model: "metallicRoughness", ..OPEN };
const TOOLS: Family = Family { category: FILTERS, section: "TextureCraft", model: "", class: "filter", features: &["imageInputs", "unwiredOutputs"] };
const MESH: Family = Family { features: &["imageInputs", "meshMaps", "unwiredOutputs"], ..TOOLS };
const MEASURE: Family = Family { section: "AxF", category: ADVANCED, model: "", features: &["imageInputs", "outputs", "parameters", "pixelProcessor"], ..OPEN };
const PIXEL: Family = Family { section: "Pixel processor", category: ADVANCED, features: &["outputs", "pixelProcessor"], ..TOOLS };
const PATTERN: Family = Family { section: "FX-Map", class: "texture_generator", features: &["outputs", "pattern"], ..PIXEL };
const SCAN: Family = Family { category: SCANS, section: "Scan processing", features: &["outputs", "normal", "pixelProcessor"], ..OPEN };
const SPECULAR: Family = Family { section: "Others", model: "specularGlossiness", ..OPEN };
const BARE: Family = Family { category: EMPTY, section: "Others", model: "", class: "", features: &[] };

pub const STARTERS: &[Starter] = &[
    OPEN.entry(source!("layered"), "Base", "Six surface maps. Height feeds both normals and contact shading."),
    OPEN.entry(source!("layered_direction"), "Anisotropy", "Stretch the reflection along a tangent and tune its intensity."),
    OPEN.entry(source!("layered_coat"), "Coat", "A polished red coating with its own normal, tint and tangent."),
    OPEN.entry(source!("layered_scatter"), "Subsurface", "A translucent dielectric with independent scattering tint, radius and weight."),
    OPEN.entry(source!("layered_fibers"), "Fuzz", "Blue fibers with a separate color, strength and roughness."),
    Starter {
        capabilities: &["outputs", "normal", "valueProcessor"],
        ..OPEN.entry(source!("layered_full"), "Complete", "The full layered surface with glass, film, emission and geometry controls.")
    },
    STANDARD.entry(source!("standard"), "Metallic Roughness", "Six surface outputs including an editable normal operation."),
    STANDARD.entry(source!("directional"), "Anisotropy", "Independent orientation and intensity for directional reflection."),
    Starter {
        material_model: "metallicRoughnessCoated",
        ..STANDARD.entry(source!("coat"), "Coated", "A separate clear layer with its own normal and roughness.")
    },
    Starter {
        material_model: "metallicRoughnessSss",
        capabilities: &["outputs", "normal", "valueProcessor"],
        ..STANDARD.entry(source!("scatter"), "SSS", "A scattering map with numeric and toggle outputs.")
    },
    STANDARD.entry(source!("sheen"), "Sheen", "A soft reflective lobe with color and roughness."),
    Starter {
        capabilities: &["outputs", "normal", "valueProcessor"],
        ..STANDARD.entry(source!("full"), "Complete", "Surface maps with coat, sheen, anisotropy and scattering controls.")
    },
    Starter {
        aspect: Some([2, 1]),
        section: "HDRi",
        category: LIGHTING,
        graph_type: "light",
        ..PIXEL.entry(source!("panorama"), "Studio", "Four adjustable lighting components produce a wide floating-point image.")
    },
    TOOLS.entry(source!("filter_gray"), "Generic Filter", "A single grayscale interface. Add your processing chain before publishing."),
    TOOLS.entry(source!("filter_surface"), "Specific Filter", "A color image and three grayscale maps. Outputs start unwired."),
    MESH.entry(source!("filter_mesh"), "Filter w/ mesh maps", "Four surface images, seven mesh maps and four unwired outputs."),
    Starter {
        graph_type: "mesh_based_generator",
        capabilities: &["meshMaps", "imageInputs", "parameters", "unwiredOutputs"],
        ..MESH.entry(source!("generator_mesh"), "Generator", "Seven mesh maps and grouped controls with an unwired output.")
    },
    Starter {
        material_model: "metallicRoughness",
        ..MEASURE.entry(
            source!("measured_metal"),
            "AxF to Metallic Roughness",
            "Supply ten texture maps to approximate a metallic finish. This graph processes images and cannot open AxF files.",
        )
    },
    Starter {
        material_model: "specularGlossiness",
        ..MEASURE.entry(
            source!("measured_gloss"),
            "AxF to Specular Glossiness",
            "Derive gloss and reflection from ten texture maps. This graph processes images and cannot open AxF files.",
        )
    },
    Starter {
        capabilities: &["imageInputs", "outputs", "parameters", "valueProcessor"],
        ..MEASURE.entry(
            source!("measured"),
            "AxF to AxF",
            "Pass through ten texture maps alongside feature and model values. AxF files cannot be read or written here.",
        )
    },
    PIXEL.entry(source!("convolution"), "Convolution", "Smooth a round shape with a nine-sample filter and shade it with a linear gradient."),
    PIXEL.entry(source!("loop"), "Loop", "A bounded loop creates a terraced height field."),
    Starter {
        capabilities: &["outputs", "pattern", "parameters"],
        ..PATTERN.entry(source!("lattice"), "Grid", "Set rows and columns independently on a repeated stamp pattern.")
    },
    PATTERN.entry(source!("noise"), "Noise", "Scatter soft grains using a position function."),
    Starter {
        material_model: "metallicRoughness",
        ..SCAN.entry(source!("scan_metal"), "Metallic Roughness", "Adjust color and elevation to create five metallic surface maps.")
    },
    Starter {
        material_model: "specularGlossiness",
        ..SCAN.entry(source!("scan_gloss"), "Specular Glossiness", "Adjust color and elevation to create five glossy surface maps.")
    },
    SPECULAR.entry(source!("specular"), "Specular Glossiness", "A diffuse color, reflection tint, gloss, normal and elevation."),
    Starter { material_model: "blinn", ..SPECULAR.entry(source!("highlight"), "Blinn", "Diffuse color, normal and highlight tint.") },
    Starter {
        section: "Others",
        capabilities: &["outputs", "normal", "valueProcessor"],
        ..STANDARD.entry(
            source!("interchange"),
            "USD Preview Surface",
            "Build ten image channels and two scalar values for a USD preview surface. The graph does not write a USD file.",
        )
    },
    BARE.entry(("empty", &[]), "Empty", "Begin with an empty canvas."),
];

const FUNCTION: Starter = Starter { kind: "function", aspect: None, ..BARE.entry(("function", &[]), "Function graph", "A standalone function.") };
const PACKAGE: Starter = Starter { kind: "package", aspect: None, ..BARE.entry(("package", &[]), "Empty package", "A package with no graphs.") };

/// Non-material actions and historical command identifiers stay outside the catalog.
pub fn starter(id: &str) -> Option<&'static Starter> {
    match id {
        "function" => Some(&FUNCTION),
        "package" => Some(&PACKAGE),
        "pbr" => starter("standard"),
        "atomics" => starter("loop"),
        _ => STARTERS.iter().find(|card| card.id == id),
    }
}

impl Starter {
    pub fn kind_label(&self) -> &'static str {
        match self.kind {
            "package" => "Package",
            "function" => "Function",
            _ => "Material",
        }
    }
    pub fn linked_height(&self, width: u32) -> u32 {
        let [x, y] = self.aspect.unwrap_or([1, 1]);
        (width / x.max(1)).saturating_mul(y).max(1)
    }
}
