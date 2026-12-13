//! SHA-1, for piece checks and info hashes (ring's, which uses the CPU's SHA instructions).

use ring::digest::{Context, SHA1_FOR_LEGACY_USE_ONLY};

pub struct Sha1(Context);

impl Sha1 {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self(Context::new(&SHA1_FOR_LEGACY_USE_ONLY))
    }

    pub fn update(&mut self, b: &[u8]) {
        self.0.update(b)
    }

    pub fn finish(self) -> [u8; 20] {
        self.0
            .finish()
            .as_ref()
            .try_into()
            .expect("SHA-1 is 20 bytes")
    }
}

pub fn sha1(b: &[u8]) -> [u8; 20] {
    let mut h = Sha1::new();
    h.update(b);
    h.finish()
}

#[cfg(test)]
mod tests {
    #[test]
    fn known_digest() {
        assert_eq!(
            hex::encode(super::sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
    }
}
