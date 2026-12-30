#[derive(Clone)]
pub(super) struct MipChain {
    pub original: wgpu::Buffer,
    pub mips: wgpu::Buffer,
    pub descriptor: [u32; 4],
}

impl MipChain {
    pub fn bytes(&self) -> u64 {
        self.original.size() + if self.original == self.mips { 0 } else { self.mips.size() }
    }
}
