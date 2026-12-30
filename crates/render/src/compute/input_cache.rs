mod entry;

use super::input_identity::InputIdentity;
use entry::Entry;
use materialcraft_nodes::atomic::MaterialInput;
use std::collections::VecDeque;

/// Per-device derived inputs. Never extend the lifetime of the source image
pub(super) struct InputCache<K, V> {
    entries: VecDeque<Entry<K, V>>,
}

impl<K, V> Default for InputCache<K, V> {
    fn default() -> Self {
        Self { entries: VecDeque::new() }
    }
}

impl<K: PartialEq, V: Clone> InputCache<K, V> {
    pub fn get(&mut self, input: MaterialInput<'_>, key: &K) -> Option<V> {
        let position = self.entries.iter().rposition(|entry| entry.size == input.size() && &entry.key == key && entry.source.matches(input))?;
        let entry = self.entries.remove(position)?;
        let value = entry.value.clone();
        self.entries.push_back(entry);
        Some(value)
    }

    pub fn insert(&mut self, input: MaterialInput<'_>, key: K, value: V, bytes: u64) {
        // Bound tiny planes by count and larger ones by one legacy working plane
        const MAX_ENTRIES: usize = 32;
        const LIMIT: u64 = super::MAX_PLANE_BYTES as u64;
        if bytes == 0 || bytes > LIMIT {
            return;
        }

        self.trim(LIMIT - bytes);
        if self.entries.len() == MAX_ENTRIES {
            self.entries.pop_front();
        }
        self.entries.push_back(Entry { source: InputIdentity::new(input), size: input.size(), key, value, bytes });
    }

    pub fn trim(&mut self, available: u64) -> u64 {
        self.entries.retain(|entry| entry.source.live());
        let mut bytes: u64 = self.entries.iter().map(|entry| entry.bytes).sum();
        while bytes > available {
            let Some(entry) = self.entries.pop_front() else { break };
            bytes -= entry.bytes;
        }
        available - bytes
    }
}
