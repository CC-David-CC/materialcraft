use super::InputIdentity;

pub(super) struct Entry<K, V> {
    pub(super) source: InputIdentity,
    pub(super) size: [u32; 2],
    pub(super) key: K,
    pub(super) value: V,
    pub(super) bytes: u64,
}
