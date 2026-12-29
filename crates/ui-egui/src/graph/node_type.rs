use materialcraft_engine::core::PatternNodeKind;

/// A material definition, Function operation (including processors), or FX-Map kind.
#[derive(Clone, Copy)]
pub(crate) enum NodeType<'a> {
    Material(&'a str),
    Function(&'a str),
    Pattern(PatternNodeKind),
}

impl NodeType<'_> {
    pub(super) fn is_routing_dot(self) -> bool {
        matches!(self, Self::Material("dot") | Self::Function("passthrough") | Self::Pattern(PatternNodeKind::Dot))
    }

    pub(crate) fn icon(self) -> Option<craft_behavior::IconId> {
        let name = match self {
            Self::Material(def) => {
                super::toolbar::ATOMIC_QUICK.iter().copied().flatten().chain(std::iter::once(&super::toolbar::DOT)).find(|(id, _)| *id == def)?.1
            }
            Self::Function(op) => crate::function::library::operation_icon(op),
            Self::Pattern(kind) => crate::pattern::kind::icon_name(kind),
        };

        Some(craft_behavior::IconId::new(name))
    }
}
