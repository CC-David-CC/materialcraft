choice! {
    /// What the renderer shows on the mesh in place of the lit material, to inspect the mesh and its shading data
    DiagnosticMode {
        None => "none", "None";
        Emission => "emission", "Emission";
        VertexColors => "vertexColors", "Vertex colors";
        Uvs => "uvs", "Uvs";
        GeometricNormals => "geometricNormals", "Geometric normals";
        InterpolatedNormals => "interpolatedNormals", "Interpolated normals";
        ShadingNormals => "shadingNormals", "Shading basis normals";
        ShadingTangents => "shadingTangents", "Shading basis tangents";
        ShadingBitangents => "shadingBitangents", "Shading basis bitangents";
        Primitives => "primitives", "Primitives";
    }
}

impl DiagnosticMode {
    /// The number the GPU viewport's shader reads (0 = none, then in menu order)
    pub fn index(self) -> u32 {
        DiagnosticMode::ALL.iter().position(|&mode| mode == self).unwrap_or(0) as u32
    }

    /// The mode shows numbers (normals, UVs, triangle colors) that reach the screen as they are: 0.5 is mid gray. The
    /// colors (emission, vertex colors) and the lit material are encoded for display instead
    pub fn shows_data(self) -> bool {
        !matches!(self, DiagnosticMode::None | DiagnosticMode::Emission | DiagnosticMode::VertexColors)
    }
}
