//! Hashes, seeds and the byte encoder behind every persisted id.
//!
//! Changing any output here re-keys stored rows; the goldens in the tests pin them.

/// FNV-1a, 64 bit.
pub fn fnv1a64(b: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &x in b {
        h ^= u64::from(x);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// The splitmix64 finaliser.
pub fn mix64(mut z: u64) -> u64 {
    z ^= z >> 30;
    z = z.wrapping_mul(0xbf58476d1ce4e5b9);
    z ^= z >> 27;
    z = z.wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

/// One splitmix64 step from state `x`.
pub fn splitmix64(x: u64) -> u64 {
    mix64(x.wrapping_add(0x9e3779b97f4a7c15))
}

/// A well-mixed 64-bit hash of `b`.
pub fn h64(b: &[u8]) -> u64 {
    mix64(fnv1a64(b))
}

/// A 128-bit hash: `h64(b)` then `h64(0xFF ‖ b)`, each little-endian.
pub fn h128(b: &[u8]) -> [u8; 16] {
    let mut prefixed = Vec::with_capacity(b.len() + 1);
    prefixed.push(0xFF);
    prefixed.extend_from_slice(b);
    let mut out = [0u8; 16];
    out[..8].copy_from_slice(&h64(b).to_le_bytes());
    out[8..].copy_from_slice(&h64(&prefixed).to_le_bytes());
    out
}

/// Builds the byte string an id is hashed from.
#[derive(Debug, Default, Clone)]
pub struct Encoder(Vec<u8>);

impl Encoder {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    /// A `u32` LE length, then the UTF-8 bytes.
    pub fn str(&mut self, s: &str) {
        self.0.extend_from_slice(&(s.len() as u32).to_le_bytes());
        self.0.extend_from_slice(s.as_bytes());
    }

    pub fn i64(&mut self, v: i64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    /// LE bits; `-0.0` encodes as `0.0` so equal values hash equal.
    pub fn f64(&mut self, v: f64) {
        let v = if v == 0.0 { 0.0 } else { v };
        self.0.extend_from_slice(&v.to_le_bytes());
    }

    pub fn u8(&mut self, v: u8) {
        self.0.push(v);
    }

    pub fn bytes(&mut self, b: &[u8]) {
        self.0.extend_from_slice(b);
    }

    pub fn finish(self) -> Vec<u8> {
        self.0
    }
}

/// One seed per row key.
pub fn row_seeds(keys: &[[u8; 16]]) -> Vec<u64> {
    keys.iter().map(|k| splitmix64(h64(k))).collect()
}

/// The seed for a prediction scored against one observation version.
pub fn seed_for(prediction_id: &[u8; 16], obs_version: &[u8; 16]) -> u64 {
    let mut b = [0u8; 32];
    b[..16].copy_from_slice(prediction_id);
    b[16..].copy_from_slice(obs_version);
    splitmix64(h64(&b))
}

/// A uniform draw strictly inside (0, 1) from a seed.
pub fn unit_uniform(s: u64) -> f64 {
    ((s >> 11) as f64 + 0.5) * 2f64.powi(-53)
}
