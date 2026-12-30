/// How the window samples the picture
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Sampling {
    /// Texels are magnified with nearest sampling
    pub(super) sharp: bool,
    /// The texture repeats past its edges
    pub(super) wrap: bool,
}
