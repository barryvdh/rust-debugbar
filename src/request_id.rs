use crate::util::now;

/// Generates unique ids for requests.
pub trait RequestIdGenerator: Send + Sync {
    fn generate(&self) -> String;
}

/// Generates time-sortable ids: a 48-bit millisecond timestamp followed by 80 random bits.
#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultRequestIdGenerator;

pub(crate) fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    if getrandom::getrandom(&mut bytes).is_err() {
        // Fall back to the randomly seeded std hasher
        use std::hash::{BuildHasher, Hasher};
        for chunk in bytes.chunks_mut(8) {
            let value = std::collections::hash_map::RandomState::new()
                .build_hasher()
                .finish()
                .to_le_bytes();
            chunk.copy_from_slice(&value[..chunk.len()]);
        }
    }
    bytes
}

impl RequestIdGenerator for DefaultRequestIdGenerator {
    fn generate(&self) -> String {
        let millis = (now() * 1000.0) as u64;
        let mut id = String::with_capacity(32);
        for byte in millis.to_be_bytes()[2..]
            .iter()
            .chain(random_bytes::<10>().iter())
        {
            id.push_str(&format!("{byte:02x}"));
        }
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_sortable() {
        let generator = DefaultRequestIdGenerator;
        let a = generator.generate();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let b = generator.generate();
        assert_eq!(a.len(), 32);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
        assert!(a < b);
    }
}
