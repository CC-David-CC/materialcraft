use materialcraft_geom::Mesh;
use materialcraft_geom::view::View3d;

use crate::Look;

/// Most of a mesh's material groups an added material can take; a group past them shows the default material
pub const MATERIAL_GROUPS: usize = View3d::MAX_MATERIAL_GROUPS;

/// The added materials of a frame (see [`View3d::materials`]): the look of each and which of the mesh's material
/// groups it paints. The default material, [`crate::Settings::look`], paints the rest
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MeshMaterials {
    looks: [Option<Look>; View3d::MAX_MATERIALS],
    /// One bit per material group of the mesh, for each added material
    groups: [u64; View3d::MAX_MATERIALS],
}

impl MeshMaterials {
    /// The added materials of `view` on `mesh`'s groups, by group name. A group named by several takes the first
    pub fn of(view: &View3d, mesh: &Mesh) -> MeshMaterials {
        let mut materials = MeshMaterials::default();
        let mut taken = 0_u64;
        for (index, added) in view.materials.iter().take(View3d::MAX_MATERIALS).enumerate() {
            let groups = mesh
                .materials
                .iter()
                .take(MATERIAL_GROUPS)
                .enumerate()
                .filter(|(_, name)| added.parts.contains(name))
                .fold(0_u64, |bits, (group, _)| bits | (1 << group))
                & !taken;
            taken |= groups;
            materials.groups[index] = groups;
            materials.looks[index] = Some(Look::for_material(view, Some(added)));
        }

        materials
    }

    /// The material that paints group `group` of the mesh: 0 for the default, 1 onward for the added ones
    pub fn slot(&self, group: usize) -> usize {
        if group >= MATERIAL_GROUPS {
            return 0;
        }

        self.groups.iter().zip(&self.looks).position(|(bits, look)| look.is_some() && bits >> group & 1 == 1).map_or(0, |index| index + 1)
    }

    /// The look of slot `slot` (0 or past the added materials: `default`)
    pub fn look<'a>(&'a self, slot: usize, default: &'a Look) -> &'a Look {
        slot.checked_sub(1).and_then(|index| self.looks.get(index)).and_then(Option::as_ref).unwrap_or(default)
    }

    /// The looks of the added materials that exist, in order
    pub fn added(&self) -> impl Iterator<Item = &Look> {
        self.looks.iter().flatten()
    }

    /// Only assigned materials can require extra maps or a CPU rendering fallback.
    pub fn assigned(&self) -> impl Iterator<Item = &Look> {
        self.groups.iter().zip(&self.looks).filter(|(groups, _)| **groups != 0).filter_map(|(_, look)| look.as_ref())
    }
}
