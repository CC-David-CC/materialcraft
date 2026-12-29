//! The kind of library entry a filter rule looks at.

use materialcraft_engine::{LibraryEntry, LibraryItem};
use serde::{Deserialize, Serialize};

/// The kind of entry a filter rule looks at: every entry, or one kind of resource, as the reference's first rule menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RuleScope {
    /// Every entry.
    #[default]
    All,
    /// A native node, function operation or FX-Map node.
    AtomicNode,
    /// An image.
    Bitmap,
    /// An entry starred as a favourite.
    Favorites,
    /// A font; MaterialCraft's library has none yet.
    Font,
    /// A function graph from a package.
    Function,
    /// A graph from a package.
    Graph,
    /// A mesh; MaterialCraft's library has none yet.
    Mesh,
    /// A vector graphic; MaterialCraft's library has none yet.
    VectorGraphic,
}

impl RuleScope {
    /// Every scope, in the order the rule menu lists them.
    pub const ALL: [RuleScope; 9] = [
        RuleScope::All,
        RuleScope::AtomicNode,
        RuleScope::Bitmap,
        RuleScope::Favorites,
        RuleScope::Font,
        RuleScope::Function,
        RuleScope::Graph,
        RuleScope::Mesh,
        RuleScope::VectorGraphic,
    ];

    /// The menu label.
    pub fn label(self) -> &'static str {
        match self {
            RuleScope::All => "All",
            RuleScope::AtomicNode => "Atomic Node",
            RuleScope::Bitmap => "Bitmap",
            RuleScope::Favorites => "Favorites",
            RuleScope::Font => "Font",
            RuleScope::Function => "Function",
            RuleScope::Graph => "Graph",
            RuleScope::Mesh => "Mesh",
            RuleScope::VectorGraphic => "Vector Graphic",
        }
    }

    /// Whether `entry` is of this kind; `favorite` says whether it is starred.
    pub fn takes(self, entry: &LibraryEntry, favorite: bool) -> bool {
        match self {
            RuleScope::All => true,
            RuleScope::AtomicNode => {
                matches!(&entry.item, LibraryItem::Node { def } if def != "dot")
                    || matches!(entry.item, LibraryItem::Operation { .. } | LibraryItem::Pattern { .. })
            }
            RuleScope::Bitmap => {
                matches!(entry.item, LibraryItem::Bitmap { .. } | LibraryItem::Environment { .. })
                    || matches!(&entry.item, LibraryItem::ImageResource{file,..} if materialcraft_engine::formats::resource_kind(file)==materialcraft_engine::formats::ResourceKind::Bitmap)
            }
            RuleScope::Favorites => favorite,
            RuleScope::Function => matches!(entry.item, LibraryItem::FunctionInstance { .. }),
            RuleScope::Graph => matches!(entry.item, LibraryItem::Instance { .. }),
            RuleScope::VectorGraphic => {
                matches!(&entry.item, LibraryItem::ImageResource{file,..} if materialcraft_engine::formats::resource_kind(file)==materialcraft_engine::formats::ResourceKind::Svg)
            }
            RuleScope::Font | RuleScope::Mesh => false,
        }
    }
}
