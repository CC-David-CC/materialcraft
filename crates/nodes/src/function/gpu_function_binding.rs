#[derive(Clone, PartialEq, Eq)]
pub enum GpuFunctionBinding {
    Image(usize),
    Value(String),
}
