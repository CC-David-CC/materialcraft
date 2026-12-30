use crate::MaterialCraftApp;

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
pub(crate) enum EditorTarget {
    #[default]
    Material,
    Function,
    Pattern,
}

impl EditorTarget {
    pub(crate) const ALL: [Self; 3] = [Self::Material, Self::Function, Self::Pattern];

    pub(crate) fn graph_name(self) -> &'static str {
        match self {
            Self::Material => "Compositing graph",
            Self::Function => "Function graph",
            Self::Pattern => "FX-Map graph",
        }
    }

    /// Each canvas has its own creation keys inside the common graph command scope.
    pub(crate) fn node_scope(self) -> craft_keymap::CommandScope {
        craft_keymap::CommandScope::new(match self {
            Self::Material => "materialcraft.compositing",
            Self::Function => "materialcraft.function",
            Self::Pattern => "materialcraft.pattern",
        })
    }

    pub(crate) fn node_prefix(self) -> &'static str {
        match self {
            Self::Material => crate::node_shortcuts::NODE_ADD,
            Self::Function => "node.function.",
            Self::Pattern => "node.pattern.",
        }
    }

    pub(crate) fn binds(self, entry: &materialcraft_engine::LibraryEntry) -> bool {
        use materialcraft_engine::{LibraryCanvas, LibraryItem};

        entry.missing.is_none()
            && !matches!(entry.item, LibraryItem::Bitmap { .. })
            && match entry.canvas {
                LibraryCanvas::Any => true,
                LibraryCanvas::Material => self == Self::Material,
                LibraryCanvas::Function => self == Self::Function,
                LibraryCanvas::Pattern => self == Self::Pattern,
                LibraryCanvas::View3d => false,
            }
    }

    pub(crate) fn annotation_active(app: &MaterialCraftApp) -> bool {
        app.session.annotation_selection.is_some() && app.session.annotation_target == app.graph.annotation_target
    }

    pub(crate) fn resolve(app: &MaterialCraftApp) -> Self {
        if app.function_editor.as_ref().is_some_and(|editor| editor.current(app).is_some()) {
            Self::Function
        } else if crate::pattern::active(app) {
            Self::Pattern
        } else if app.session.graph().is_ok_and(|graph| graph.function.is_some()) {
            Self::Function
        } else {
            Self::Material
        }
    }
}
