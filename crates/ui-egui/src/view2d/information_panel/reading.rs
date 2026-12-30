use super::PixelReadout;

pub(super) enum Reading {
    Ready(PixelReadout),
    Pending,
    Failed,
}
