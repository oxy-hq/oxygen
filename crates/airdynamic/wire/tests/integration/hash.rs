use oxy_airdynamic_wire::hash::{
    Encoder, fnv1a64, h64, h128, row_seeds, seed_for, splitmix64, unit_uniform,
};
use proptest::prelude::*;

#[test]
fn fnv_and_splitmix_goldens() {
    assert_eq!(fnv1a64(b""), 0xcbf29ce484222325);
    assert_eq!(fnv1a64(b"a"), 0xaf63dc4c8601ec8c);
    assert_eq!(splitmix64(0), 0xe220a8397b1dcdaf);
    assert_eq!(h64(b"a"), 0x02c0bdbf481420f8);
}

#[test]
fn h128_halves() {
    let h = h128(b"a");
    assert_eq!(h[..8], h64(b"a").to_le_bytes());
    assert_eq!(h[8..], h64(b"\xffa").to_le_bytes());
}

#[test]
fn row_seeds_empty_and_pairs() {
    assert_eq!(row_seeds(&[]), Vec::<u64>::new());
    let k = [7u8; 16];
    assert_eq!(row_seeds(&[k]), vec![splitmix64(h64(&k))]);
}

#[test]
fn seed_for_concatenates() {
    let (a, b) = ([1u8; 16], [2u8; 16]);
    let mut c = a.to_vec();
    c.extend_from_slice(&b);
    assert_eq!(seed_for(&a, &b), splitmix64(h64(&c)));
}

#[test]
fn encoder_layout() {
    let mut e = Encoder::new();
    e.str("ab");
    e.i64(-1);
    e.f64(-0.0);
    e.u8(9);
    e.bytes(&[5, 6]);
    let mut want = vec![2, 0, 0, 0, b'a', b'b'];
    want.extend_from_slice(&(-1i64).to_le_bytes());
    want.extend_from_slice(&0f64.to_le_bytes());
    want.extend_from_slice(&[9, 5, 6]);
    assert_eq!(e.finish(), want);
}

proptest! {
    #[test]
    fn unit_uniform_is_open_unit(s in any::<u64>()) {
        let u = unit_uniform(s);
        prop_assert!(u > 0.0 && u < 1.0);
    }
}
