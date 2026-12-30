use materialcraft_nodes::atomic::LevelsCurve;
use std::collections::VecDeque;
use wgpu::{Buffer, BufferUsages, Device};

/// Read-only tables can outlive a seed change without retaining any source images.
#[derive(Default)]
pub(super) struct LevelsTables(VecDeque<(LevelsCurve, Buffer)>);

impl LevelsTables {
    pub(super) fn bind(&mut self, device: &Device, curve: &LevelsCurve, uploaded: &mut u64, reused: &mut u64) -> Option<Buffer> {
        if let Some(index) = self.0.iter().position(|(key, _)| key.same_table(curve)) {
            let entry = self.0.remove(index)?;
            let buffer = entry.1.clone();
            *reused += buffer.size();
            self.0.push_back(entry);
            return Some(buffer);
        }

        let table = curve.table();
        let buffer = super::super::initialized_buffer(device, "Material levels table", BufferUsages::STORAGE, bytemuck::cast_slice(&table))?;
        *uploaded += buffer.size();

        // At most one 2K packed color plane, further limited by the device storage budget
        const MAX_BYTES: u64 = 2048 * 2048 * 4 * size_of::<u16>() as u64;
        self.0.push_back((curve.clone(), buffer.clone()));
        self.trim(MAX_BYTES);
        Some(buffer)
    }

    pub(super) fn trim(&mut self, limit: u64) -> u64 {
        let mut bytes = self.0.iter().map(|(_, buffer)| buffer.size()).sum::<u64>();
        while bytes > limit {
            let Some((_, buffer)) = self.0.pop_front() else { break };
            bytes -= buffer.size();
        }
        limit - bytes
    }
}
