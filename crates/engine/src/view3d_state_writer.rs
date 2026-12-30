use std::io::{self, Write};

use super::view3d_state_file::View3dStateFile;

/// Enforce the same encoded byte limit for a dry run and an actual save.
pub(super) struct View3dStateWriter<W> {
    output: W,
    remaining: u64,
}

impl<W: Write> View3dStateWriter<W> {
    pub(super) fn new(output: W) -> Self {
        Self { output, remaining: View3dStateFile::MAX_BYTES }
    }
}

impl<W: Write> Write for View3dStateWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() as u64 > self.remaining {
            return Err(io::Error::other("too large for a 3D view state"));
        }

        let written = self.output.write(bytes)?;
        self.remaining -= written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}
