use egui::Pos2;

/// A graph port identified by its node and port name.
pub(crate) type PortKey = (materialcraft_engine::core::NodeId, String);

/// The wire direction associated with a node search.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SearchWire {
    /// A wire pulled from this output: it feeds the new node.
    From(PortKey),
    /// A wire pulled from this input: the new node's output feeds it.
    To(PortKey),
}

/// What a node search can add.
#[derive(Clone, Debug)]
pub(crate) enum SearchPick {
    /// A node definition.
    Definition(&'static str),
    /// An instance of a library graph (`package` is its `sbs://` path) or of a graph in the current package.
    Graph { package: Option<String>, graph: String, port: String },
    /// A Function graph node.
    Function(crate::function::library::FunctionLibraryDrag),
}

/// One row in a node search result list.
#[derive(Clone, Debug)]
pub(crate) struct SearchCandidate {
    /// The row label.
    pub label: String,
    /// The category shown at the row's end.
    pub group: String,
    /// The item added when this result is chosen.
    pub pick: SearchPick,
}

/// The state of the node search shared by graph editors.
#[derive(Clone, Debug)]
pub(crate) struct NodeSearch {
    pub(crate) at: Pos2,
    pub(crate) text: String,
    pub(crate) wire: Option<SearchWire>,
    pub(crate) editor: super::editor_target::EditorTarget,
    /// Compatible graphs for this material wire, indexed once when the popup opens.
    pub(crate) graphs: Vec<(String, SearchCandidate)>,
    pub(crate) graph_revision: (u64, u64),
    /// The Function graph a search in the Function editor belongs to (graph, owner node, target), bound on the search's
    /// first pass: another Function graph opened in the editor drops the search, whose wire names this graph's nodes.
    pub(crate) function: Option<(usize, Option<materialcraft_engine::core::NodeId>, crate::function::FunctionTarget)>,
}
