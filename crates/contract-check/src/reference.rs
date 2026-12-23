//! 参照の書き方（約束2章）。形の上で参照を置く場所の文字列にだけ使う。

use std::sync::LazyLock;

use regex::Regex;

/// 書き方が違えば、その説明。旧版の参照、`name:`、知らない製品の参照は見ない。
pub(crate) fn problem(text: &str) -> Option<&'static str> {
    // 箇所は5つだけ。
    const PLACE: &str = concat!(
        r"(sec=.+|line=[1-9][0-9]*(-[1-9][0-9]*)?|page=[1-9][0-9]*",
        r"|t=[0-9]+(\.[0-9]+)?(-[0-9]+(\.[0-9]+)?)?|turn=[1-9][0-9]*(-[1-9][0-9]*)?)"
    );
    static PRODUCT: LazyLock<Regex> = LazyLock::new(|| fixed("^(wmh|kbp|acz):"));
    static FULL: LazyLock<Regex> = LazyLock::new(|| {
        fixed(&format!(
            "^(wmh|kbp|acz):[a-z]+/[0-9A-HJKMNP-TV-Z]{{26}}(@[1-9][0-9]*)?(#{PLACE})?$"
        ))
    });
    // コミットの全体には、該当箇所がない。
    static GIT: LazyLock<Regex> = LazyLock::new(|| {
        fixed(&format!(
            "^git:[^@#]+@[0-9a-f]{{7,64}}(:[^#]+(#{PLACE})?)?$"
        ))
    });
    // 今の値だけの種類は、版を持たない。
    static CURRENT: LazyLock<Regex> =
        LazyLock::new(|| fixed("^(wmh:(project|actor|run)|acz:(profile|workspace))/[^#]*@"));
    let form = if text.starts_with("git:") {
        &GIT
    } else if PRODUCT.is_match(text) {
        &FULL
    } else {
        return None;
    };
    if text.contains(char::is_whitespace) {
        Some("参照に空白がある")
    } else if !form.is_match(text) {
        Some("参照の書き方が違う")
    } else if CURRENT.is_match(text) {
        Some("版のない種類に、版が付いている")
    } else {
        None
    }
}

fn fixed(source: &str) -> Regex {
    Regex::new(source).expect("固定の正規表現")
}
