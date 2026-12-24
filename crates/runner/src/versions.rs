//! 約束の版が合わないWMH（S9、約束の1章「版の違い」）。
//!
//! ほかの版の実物がないので、中継役が、KBPへの返事の `contract` だけを替えて名乗る。返事のほかの
//! 形は、今の版のまま。

use std::collections::BTreeSet;
use std::fs;

use serde_json::{Value, json};

use crate::PRODUCTS;
use crate::actor::list;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::{Draft, Scenario};
use crate::scenarios::Stage;
use crate::sends::answer;
use crate::settings::files;
use crate::trial::{Step, Trial};

/// 台本の印。
const AT: &str = "<版を替えるWMH>";
const VERSION: &str = "<WMHの版>";
const ROW: &str = "WMHの版を替える";

/// 名乗る版と、更新する製品。古い方を更新する。
pub type Version = (&'static str, &'static str);
pub const OLD: Version = ("0.8", "WMH");
pub const NEW: Version = ("0.10", "KBP");

/// 相手に尋ねないと決められない操作の、断りの記号と終了コード。S9の期待は、ここだけに書く。
pub const REFUSED: (&str, i64) = ("unsupported", 2);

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

const CHECKS: [&str; 3] = ["init の答え", "更新する製品", "残ったもの"];
/// `init` の呼び出しと、そのときWMHが名乗る版。
const INITS: [(&str, Option<Version>); 3] = [
    ("古い版", Some(OLD)),
    ("新しい版", Some(NEW)),
    ("戻った後", None),
];

/// 合わない版のWMHにつなぐ `kbp init`。断っている間は何も残らず、戻れば、同じ操作IDで通る。
pub fn init() -> Scenario {
    let title = "対応しない版のWMHに kbp init でつなぎ、戻ってから送り直す";
    let [answers, update, left] = expected(false);
    let draft = Scenario::draft("S9-init", &["IGK-10"], title).uses(&["wmh", "kbp"]);
    let unguarded = unturned("init", 1, &[INITS[0].0, INITS[1].0]);
    let unguarded = unguarded.falls(CHECKS[0], answers);
    let unguarded = unguarded.falls(CHECKS[1], update).falls(CHECKS[2], left);
    let guarded = turned(draft).checks(&CHECKS).unguarded(unguarded);
    guarded.steps(inits)
}

/// [`CHECKS`] の値。`checked` は、KBPが版の違いを見ているか。
fn expected(checked: bool) -> [Value; 3] {
    let [mut answers, mut update, mut left] = [(); 3].map(|()| json!({}));
    for (name, version) in INITS {
        let old = version.filter(|_| checked).map(|(_, old)| old);
        answers[name] = json!(if old.is_some() { REFUSED } else { ("ok", 0) });
        update[name] = json!(Vec::from_iter(old));
        left[name] = match old {
            Some(_) => json!([]),
            None => json!(["KBPのデータ", "cosmos.toml"]),
        };
    }
    [answers, update, left]
}

fn inits(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, false)?;
    let add = stage.person.ask("wmh", "自動処理", &["actor", "add"]);
    let add = add.input(json!({"name": "KBPの自動処理", "kind": "automation"}));
    let automation = stage.change(add)?["data"]["items"][0]["ref"].clone();
    // `cosmos.toml` は先に `wmh init` が作るので、KBPの設定のフォルダを分けて、作ったかを見る。
    let config = t.place.dir.join("config-kbp");
    fs::create_dir(&config)
        .and_then(|()| fs::copy(t.place.dir.join("config/kbp.toml"), config.join("kbp.toml")))
        .map_err(|e| format!("KBPの設定を分けられない: {e}"))?;
    let op = t.id();
    let [mut answers, mut update, mut left] = [(); 3].map(|()| json!({}));
    let mut last = None;
    for (name, version) in INITS {
        turn(t, version)?;
        let ask = t.person("").ask("kbp", name, &["init"]).op(&op);
        let ask = ask.env("KBP_CONFIG", &config);
        let call = ask
            .input(json!({"admin": stage.admin, "automation": automation}))
            .run()?;
        let reply = call.reply()?;
        answers[name] = json!([answer(&reply), call.exit()]);
        update[name] = to_update(&reply);
        let mut data = files(&t.place.dir.join("data/cosmos"))?;
        data.retain(|file| !file.starts_with("main/underworld/"));
        let mut made = files(&config)?;
        made.retain(|file| file != "kbp.toml");
        if !data.is_empty() {
            made.insert(0, "KBPのデータ".to_owned());
        }
        left[name] = json!(made);
        last = Some(call);
    }
    let call = last.ok_or("init がない")?;
    for (name, (seen, told)) in CHECKS
        .into_iter()
        .zip([answers, update, left].into_iter().zip(expected(true)))
    {
        t.check(name, &call, seen, told);
    }
    Ok(())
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
