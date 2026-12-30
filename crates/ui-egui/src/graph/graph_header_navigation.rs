use super::graph_header_segment::GraphHeaderSegment;

pub(super) enum GraphHeaderNavigation {
    Visit(usize),
    Open(usize, GraphHeaderSegment),
    OpenTab(usize),
    Clear(usize),
    Properties(usize),
}
