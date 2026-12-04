use std::{collections::BTreeSet, time::Duration};
use whiteboard_core::{protocol, utf16_cmp, valid_key};
/// Shared sorted-key admission rule, including self in the ten-peer limit.
pub fn admitted(local: &str, peers: impl Iterator<Item = String>) -> BTreeSet<String> {
    let mut keys: Vec<_> = peers
        .filter(|k| valid_key(k))
        .chain(std::iter::once(local.into()))
        .collect();
    keys.sort_by(|a, b| utf16_cmp(a, b));
    keys.dedup();
    keys.truncate(10);
    if keys.iter().any(|k| k == local) {
        keys.into_iter().filter(|k| k != local).collect()
    } else {
        BTreeSet::new()
    }
}
pub fn initiates(local: &str, remote: &str) -> bool {
    utf16_cmp(local, remote).is_lt()
}
pub fn retry_delay(peer: &str, attempt: u32) -> Duration {
    let hash = protocol::sha256(peer.as_bytes());
    Duration::from_millis(
        (250u64 << attempt.min(7)).min(30_000)
            + (u16::from_be_bytes([hash[0], hash[1]]) as u64 % 251),
    )
}
