//! The graph types the library's Filter by type menu keeps.

use materialcraft_engine::LibraryCanvas;
use serde::{Deserialize, Serialize};

/// The graph types the library's Filter by type menu keeps: none checked keeps every entry, otherwise the entries for
/// the checked graph types only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct LibraryTypes {
    /// Material (compositing) graphs.
    pub compositing: bool,
    /// Function graphs.
    pub functions: bool,
    /// FX-Map graphs.
    pub fx_map: bool,
}

impl LibraryTypes {
    /// The Filter by type menu's rows, in order.
    pub const LABELS: [&'static str; 3] = ["Compositing", "Functions", "Fx-Map"];

    /// Whether each row of [`LABELS`](Self::LABELS) is checked.
    pub fn checked(self) -> [bool; 3] {
        [self.compositing, self.functions, self.fx_map]
    }

    /// Checks or clears the row `at` of [`LABELS`](Self::LABELS); another index changes nothing.
    pub fn flip(&mut self, at: usize) {
        match at {
            0 => self.compositing = !self.compositing,
            1 => self.functions = !self.functions,
            2 => self.fx_map = !self.fx_map,
            _ => {}
        }
    }

    /// Whether any type is checked.
    pub fn any(self) -> bool {
        self.compositing || self.functions || self.fx_map
    }

    /// Whether an entry for `canvas` passes: every entry while nothing is checked, otherwise one whose graph type is
    /// checked. Graph items, which every graph type takes, pass only while nothing is checked.
    pub fn keeps(self, canvas: LibraryCanvas) -> bool {
        !self.any()
            || match canvas {
                LibraryCanvas::Material => self.compositing,
                LibraryCanvas::Function => self.functions,
                LibraryCanvas::Pattern => self.fx_map,
                LibraryCanvas::Any | LibraryCanvas::View3d => false,
            }
    }
}
