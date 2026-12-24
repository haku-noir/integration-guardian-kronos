//! 約束の版が合わないWMH（S9、約束の1章「版の違い」）。
//!
//! ほかの版の実物がないので、中継役が、KBPへの返事の `contract` だけを替えて名乗る。返事のほかの
//! 形は、今の版のまま。

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::PRODUCTS;
use crate::actor::list;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Draft;
use crate::trial::{Step, Trial};

/// 台本の印。
const AT: &str = "<版を替えるWMH>";
const VERSION: &str = "<WMHの版>";
const ROW: &str = "WMHの版を替える";

/// 名乗る版と、更新する製品。古い方を更新する。
pub type Version = (&'static str, &'static str);
pub const OLD: Version = ("0.8", "WMH");
pub const NEW: Version = ("0.10", "KBP");

/// 版を替える台本の行を足す。効くのは、[`turn`] で版を渡している間だけ。
pub fn turned(draft: Draft) -> Draft {
    let row = json!({"name": ROW, "product": "wmh", "contains": AT, "do": "version",
                     "value": VERSION, "times": "all"});
    draft.fault(&[BY_PRODUCT], row)
}

/// 版を替えず、今の版の返事をそのまま通す。KBPが、版の違いを見ずに進んだのと同じになる。
///
/// `at` は、版を替えるはずだった、KBPの `op` の `nth` 回目からの呼び出し。守りを外す行は、進行役の
/// 呼び出しに1つ要るので、そこを1ミリ秒待たせる。
pub fn unturned(op: &str, nth: usize, at: &[&'static str]) -> Unguarded {
    let row = json!({"name": "WMHの版を替えないで通す", "product": "kbp", "op": op, "nth": nth,
                     "times": at.len(), "do": "delay", "when": "call", "ms": 1});
    let unguarded = Unguarded::new("WMHの版を替えない（KBPが、版の違いを見ずに進むのと同じ）");
    unguarded.without(ROW).fault(at, row)
}

/// 次の呼び出しから、WMHがこの版を名乗る。`None` なら、今の版に戻る。
pub fn turn(t: &Trial, version: Option<Version>) -> Step<()> {
    if let Some((version, _)) = version {
        t.mark(VERSION, Some(version))?;
    }
    // 製品どうしの呼び出しは、必ず領域を示す（約束の1章）ので、`--space` で全部に当たる。
    t.mark(AT, version.map(|_| "--space"))
}

/// 返事の文が、更新するように示した製品。
///
/// 機械で読む場所が約束にないので、「更新」のある句に出る名前を見る。言い回しは見ない。
pub fn to_update(reply: &Value) -> Value {
    let told = list(&reply["warnings"]).chain([&reply["error"]]);
    let text = told.filter_map(|one| one["message"].as_str());
    let clauses = text.flat_map(|text| text.split(['。', '、', '\n']));
    let clauses = clauses.filter(|clause| clause.contains("更新"));
    let clauses: Vec<String> = clauses.map(str::to_ascii_lowercase).collect();
    let named = |product: &&str| clauses.iter().any(|clause| clause.contains(product));
    let found: BTreeSet<String> = PRODUCTS
        .into_iter()
        .filter(named)
        .map(str::to_ascii_uppercase)
        .collect();
    json!(found)
}

/// 約束の例の文、製品の文、製品を示さない文、両方を挙げる文。
#[test]
fn the_product_to_update_is_read_from_its_clause() {
    let warned = |text: &str| to_update(&json!({"warnings": [{"message": text}]}));
    let example = "wmh の約束は0.8で、この kbp（0.9）とつながらない。wmh を更新してください";
    assert_eq!(warned(example), json!(["WMH"]));
    let refused = "WMHと約束の版が合わないので、KBP を更新する。同じ操作IDで、後から送り直せる";
    let refused = json!({"error": {"message": refused}});
    assert_eq!(to_update(&refused), json!(["KBP"]));
    assert_eq!(warned("WMHと約束の版が合わない"), json!([]));
    assert_eq!(warned("WMHかKBPを更新する"), json!(["KBP", "WMH"]));
}
