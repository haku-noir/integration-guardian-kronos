//! 操作IDなどに使うULID。

use std::hash::{BuildHasher, Hasher, RandomState};
use std::time::{SystemTime, UNIX_EPOCH};

const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// IDの形か。
pub fn is(text: &[u8]) -> bool {
    text.len() == 26 && text[0] <= b'7' && text.iter().all(|letter| LETTERS.contains(letter))
}

/// 文の中のIDの全部。前後に英数字が続くものは、IDとみなさない。
///
/// 照合値（16進）の中に、数字だけが26文字より長く続くことがあり、IDの形に見えてしまうため。
pub fn all(text: &str) -> impl Iterator<Item = &str> {
    let words = text.split(|c: char| !c.is_ascii_alphanumeric());
    words.filter(|word| is(word.as_bytes()))
}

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
fn digits_inside_a_digest_are_not_ids() {
    let id = "01QAP8QZ005JY9NP39HYAA8SAG";
    let digits = "012345678901234567890123456";
    let text = format!(r#"{{"hex":"84f{digits}cc6","key":"kbp:entry/{id}@1","{id}":"{id}#a"}}"#);
    assert_eq!(all(&text).collect::<Vec<_>>(), [id; 3]);
}

#[test]
fn ulids_have_the_contract_form() {
    let (a, b) = (new(), new());
    assert_ne!(a, b);
    assert!(is(a.as_bytes()) && !is(b"81QAP8QZ005JY9NP39HYAA8SAG"));
    assert_eq!(a[..6], b[..6], "先頭は時刻");
    assert!(a.starts_with("01"));
}
