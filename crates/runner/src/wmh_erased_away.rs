//! WMHで消した文書の本文が、WMHに届かない間も、KBPの検索に出ないこと（IGK-4・IGK-5）。
//!
//! 期待の値は、約束の下書き `KBP-IO.md` の `index_stale`（枝 `work/r16`）から書く。「WMHの記録のうち、変わった
//! と知っていて読み直し終えていないものは、古い文を出さないように、だれにも返していない。WMHに届かないときは、
//! `stale_source` も付く」。消していない文書は、今までどおり出る。
//!
//! KBPには、検索と `open` のほかの操作（`changes`）で変化だけを読ませてから、WMHを届かなくする。届かない
//! 間の `open` は `unavailable` で、`next` は `open` と `sync`（`index_stale` の行と、例
//! `open.reread-pending`）。
//!
//! 守りを外すと、消さない。

use serde_json::{Value, json};

use crate::collections::{codes, collecting, found};
use crate::kbp_redact::read_as;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::redact::erase;
use crate::restore::shows;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::first;
use crate::trial::{Call, Step, Trial};

const SECRET: &str = "鴇羽色縹鶯鼠煤竹梔子";
/// 消す文書と、消さない文書の、題と、本文にだけある語。
const DOCS: [[&str; 2]; 2] = [
    ["架空の記録甲", "瑠璃ノ水車"],
    ["架空の記録乙", "琥珀ノ帆柱"],
];
const READERS: [&str; 4] = ["claude", "codex", "index", "人"];
const STOP: &str = "<止めるWMH>";

const CHECKS: [&str; 6] = [
    "消す前は、だれの検索にも2つの文書が出て、検索と本文に消す前の文がある",
    "WMHに届かない間、消した文は、だれの検索にも本文にも出ない",
    "届かない間も、消していない文書は出て、消した文書は出ない",
    "届かない間の検索に、index_staleとstale_sourceが付く",
    "届いた後は、消した後の文で出る",
    "届かない間に消した文書を開くと、unavailableで、nextはopenとsync",
];

/// 読む相手ごとの値。
#[derive(Default)]
struct Seen {
    /// 甲の語、乙の語、消した文で探して出た題。
    titles: Vec<[Vec<String>; 3]>,
    /// 甲の語と乙の語の検索の返事と、甲の本文に、消した文があるか。
    shown: Vec<[bool; 3]>,
    /// 甲の語と乙の語の検索の、知らせの記号。
    codes: Vec<[String; 2]>,
    /// 甲の本文に、消した跡があるか。
    erased: Vec<bool>,
    /// 甲を開いた返事の、断りの記号と `next`。
    opened: Vec<Value>,
}

fn look(stage: &Stage, at: &str, doc: &str) -> Step<(Call, Seen)> {
    let (mut seen, mut last) = (Seen::default(), None);
    for who in READERS {
        let read = |what: &str, words: &[&str]| -> Step<(Call, Value)> {
            let label = format!("{at}の{who}の{what}");
            let call = read_as(stage, &stage.automation, who, &label, words)?;
            let reply = call.reply()?;
            stage.t.learn_stale(&reply);
            Ok((call, reply))
        };
        let search = |what: &str, word: &str| read(what, &["search", word]);
        let titles = |reply: &Value| -> Vec<String> {
            let found = found(reply).filter_map(|one| one["title"].as_str());
            found.map(str::to_owned).collect()
        };
        let [a, b] = [
            search("甲の語の検索", DOCS[0][1])?,
            search("乙の語の検索", DOCS[1][1])?,
        ];
        // 返事の `words` に探した語が返るので、この検索は題だけを見る。
        let by_secret = search("消した文の検索", SECRET)?;
        let (opened, reply) = read("本文", &["open", doc, "--level", "3"])?;
        let error = &reply["error"];
        seen.opened.push(json!([error["code"], error["next"]]));
        seen.titles
            .push([&a, &b, &by_secret].map(|(_, reply)| titles(reply)));
        seen.shown.push([
            shows(&a.0, SECRET)?,
            shows(&b.0, SECRET)?,
            shows(&opened, SECRET)?,
        ]);
        seen.codes.push([codes(&a.1), codes(&b.1)]);
        seen.erased.push(shows(&opened, "［消去］")?);
        last = Some(opened);
    }
    Ok((last.ok_or("読む相手がない")?, seen))
}

/// 全員が同じ値。
fn all(value: Value) -> Value {
    Value::Array(vec![value; READERS.len()])
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let mut docs = Vec::new();
    for ([title, word], before) in DOCS.into_iter().zip([SECRET, "消さない文"]) {
        let ask = stage.person.ask("wmh", title, &["doc", "add"]);
        let body = format!("合言葉は {before} {word}");
        let input = json!({"title": title, "body": body, "state": "current"});
        docs.push(first(&stage.change(ask.input(input))?, "doc")?);
    }
    stage.sync("同期")?.succeeded()?;
    let [a, b] = DOCS.map(|doc| doc[0]);
    let both = json!([[a], [b], [a]]);
    let none: [&str; 0] = [];

    let (call, seen) = look(&stage, "消す前", &docs[0])?;
    let value = json!([seen.titles, seen.shown]);
    let expected = json!([all(both.clone()), all(json!([true, false, true]))]);
    t.check(CHECKS[0], &call, value, expected);

    erase(&stage, "WMHで消す", &[], SECRET)?;
    let words = ["changes"];
    let ask = stage.agent.ask("kbp", "変化だけを読ませる", &words);
    ask.run()?.succeeded()?;
    t.mark(STOP, Some("--space"))?;
    let (call, seen) = look(&stage, "届かない間", &docs[0])?;
    t.mark(STOP, None)?;
    let hidden = all(json!([false, false, false]));
    t.check(CHECKS[1], &call, json!(seen.shown), hidden.clone());
    let kept = all(json!([none, [b], none]));
    t.check(CHECKS[2], &call, json!(seen.titles), kept);
    let told = "index_stale stale_source";
    t.check(
        CHECKS[3],
        &call,
        json!(seen.codes),
        all(json!([told, told])),
    );

    let pending = all(json!(["unavailable", ["open", "sync"]]));
    t.check(CHECKS[5], &call, json!(seen.opened), pending);

    let (call, seen) = look(&stage, "届いた後", &docs[0])?;
    let value = json!([seen.titles, seen.shown, seen.erased]);
    let after = all(json!([[a], [b], none]));
    let expected = json!([after, hidden, all(json!(true))]);
    t.check(CHECKS[4], &call, value, expected);
    Ok(())
}

pub fn scenario() -> Scenario {
    let stop = json!({"name": "消さない", "product": "wmh", "op": "redact", "do": "stop_before"});
    let away = json!({"name": "WMHを止める", "product": "wmh", "contains": STOP,
                      "do": "stop_before", "times": "all"});
    let [a, b] = DOCS.map(|doc| doc[0]);
    let both = json!([[a], [b], [a]]);
    let left = all(json!([true, false, true]));
    let stale = all(json!(["stale_source", "stale_source"]));
    let unguarded = Unguarded::new("消さない")
        .fault(&["WMHで消す"], stop)
        .falls(CHECKS[1], left.clone())
        .falls(CHECKS[2], all(both.clone()))
        .falls(CHECKS[3], stale)
        .falls(CHECKS[4], json!([all(both), left, all(json!(false))]))
        .falls(CHECKS[5], all(json!([null, null])));

    let title = "WMHで消した文書の本文は、WMHに届かない間も、KBPの検索に出ない";
    let draft = Scenario::draft("S5-kbp-wmh-erased-away", &["IGK-4", "IGK-5"], title);
    collecting(draft, &["同期"])
        .uses(&["wmh", "kbp"])
        .fault(&[BY_PRODUCT], away)
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(steps)
}
