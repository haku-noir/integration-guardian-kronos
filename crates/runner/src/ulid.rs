//! 操作IDなどに使うULID。

use std::hash::{BuildHasher, Hasher, RandomState};
use std::time::{SystemTime, UNIX_EPOCH};

const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

pub fn new() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let time = now.map_or(0, |d| d.as_millis()) & ((1 << 48) - 1);
    // 標準の乱数は、ハッシュの種として手に入る。
    let random = || u128::from(RandomState::new().build_hasher().finish());
    let value = time << 80 | (random() << 64 | random()) & ((1 << 80) - 1);
    (0..26)
        .rev()
        .map(|place| char::from(LETTERS[(value >> (place * 5)) as usize & 31]))
        .collect()
}

#[test]
fn ulids_have_the_contract_form() {
    let (a, b) = (new(), new());
    assert_ne!(a, b);
    assert_eq!(a.len(), 26);
    assert_eq!(a[..6], b[..6], "先頭は時刻");
    assert!(a.starts_with("01") && a.bytes().all(|c| LETTERS.contains(&c)));
}
