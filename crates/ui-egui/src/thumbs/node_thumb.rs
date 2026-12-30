/// The key of a node output's picture: the cook hash and the output port.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeThumb {
    /// The cook result's key.
    pub cook: u64,
    /// The output port.
    pub port: usize,
}
