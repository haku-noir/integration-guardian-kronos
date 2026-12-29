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
//!
//! [`cited`] は、消した後にKBPが初めて知った文書へ、届かない間に、消された文を抜粋として渡し直す。届かない
//! 間に照らしていない抜粋をAIと索引に出さないことは、約束にまだなく、KBPの設計から。届いた後は原本にない
//! 文なので、だれにも出ない。守りを外すと、消さず、届かなくもしない。

use serde_json::{Value, json};

use crate::adoption::DRAFT;
use crate::collections::{codes, collecting, found};
use crate::kbp_redact::read_as;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::redact::erase;
use crate::restore::shows;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{first, proposing};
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

const CITED: [&str; 3] = [
    "届かない間に渡し直した消した文は、AIと索引に出ず、人には出る（KBPの設計から）",
    "届いた後は、渡し直した消した文は、だれにも出ない",
    "届かない間に渡した正しい抜粋は、届いた後に見える",
];

/// `doc` の `text` を抜粋にした知識を採用する。返すのは、知識の参照。
pub(crate) fn cite(stage: &Stage, name: &str, doc: &str, text: &str) -> Step<String> {
    let evidence = format!("evidence: [\"{doc}@1 | 裏付け | 二次資料 | {text}\"]");
    let draft = DRAFT
        .replace("title: 架空の知識", &format!("title: 架空の知識{name}"))
        .replace("evidence: []", &evidence);
    let made = stage.proposal(&format!("{name}の案"), &draft)?;
    stage.accepted(&format!("{name}を採用する"), &made)
}

/// 全員が知識の根拠を開く。返すのは、最後の呼び出しと、`text` が出るか。
fn quoted(stage: &Stage, at: &str, on: &str, text: &str) -> Step<(Call, Value)> {
    let (mut seen, mut last) = (Vec::new(), None);
    for who in READERS {
        let label = format!("{at}の{who}");
        let words = ["open", on, "--level", "4"];
        let call = read_as(stage, &stage.automation, who, &label, &words)?;
        stage.t.learn_stale(&call.reply()?);
        seen.push(shows(&call, text)?);
        last = Some(call);
    }
    Ok((last.ok_or("読む相手がない")?, json!(seen)))
}

fn cite_again(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let secret = format!("合言葉は {SECRET}");
    let kept = "残る一行の文";
    let bodies = [format!("{secret}\n甲の残る行の文"), kept.to_owned()];
    let mut docs = Vec::new();
    for ([title, _], body) in DOCS.into_iter().zip(bodies) {
        let ask = stage.person.ask("wmh", title, &["doc", "add"]);
        let input = json!({"title": title, "body": body, "state": "current"});
        docs.push(first(&stage.change(ask.input(input))?, "doc")?);
    }
    // 届かない間も書けるように、担当の種別を先に確かめさせる。
    let [mine, theirs] = ["慣らしの投入", "人の慣らし"];
    for (label, ask) in [
        (mine, stage.agent.ask("kbp", mine, &["capture"])),
        (theirs, stage.person.ask("kbp", theirs, &["capture"])),
    ] {
        stage.change(ask.input(json!({"body": format!("架空の{label}")})))?;
    }
    erase(&stage, "WMHで消す", &[], SECRET)?;
    let learn = |label: &str| -> Step<()> {
        let ask = stage.agent.ask("kbp", label, &["changes"]);
        ask.run()?.succeeded().map(drop)
    };
    learn("消した後の変化を読ませる")?;
    // 消した後に、KBPは2つの文書を初めて知る。
    cite(&stage, "先の甲", &docs[0], "甲の残る行の文")?;
    cite(&stage, "先の乙", &docs[1], kept)?;
    learn("知った後の変化を読ませる")?;

    t.mark(STOP, Some("--space"))?;
    let again = cite(&stage, "渡し直し", &docs[0], &secret)?;
    let right = cite(&stage, "正しい抜粋", &docs[1], kept)?;
    let (call, seen) = quoted(&stage, "届かない間", &again, SECRET)?;
    t.check(CITED[0], &call, seen, json!([false, false, false, true]));
    t.mark(STOP, None)?;
    let (call, seen) = quoted(&stage, "届いた後", &again, SECRET)?;
    t.check(CITED[1], &call, seen, all(json!(false)));
    let (call, seen) = quoted(&stage, "届いた後の正しい抜粋", &right, kept)?;
    t.check(CITED[2], &call, seen, all(json!(true)));
    Ok(())
}

pub fn cited() -> Scenario {
    let stop = json!({"name": "消さない", "product": "wmh", "op": "redact", "do": "stop_before"});
    let away = json!({"name": "WMHを止める", "product": "wmh", "contains": STOP,
                      "do": "stop_before", "times": "all"});
    let unguarded = Unguarded::new("消さず、届かなくもしない")
        .without("WMHを止める")
        .fault(&["WMHで消す"], stop)
        .falls(CITED[0], all(json!(true)))
        .falls(CITED[1], all(json!(true)));
    let title = "WMHで消した文を、届かない間に抜粋として渡し直しても、届いた後はだれにも出ない";
    let mut draft = Scenario::draft("S5-kbp-wmh-cited-away", &["IGK-4", "IGK-5"], title);
    for at in ["先の甲の案", "先の乙の案", "渡し直しの案", "正しい抜粋の案"]
    {
        draft = draft.allow(proposing(at));
    }
    draft
        .uses(&["wmh", "kbp"])
        .fault(&[BY_PRODUCT], away)
        .checks(&CITED)
        .unguarded(unguarded)
        .steps(cite_again)
}
