//! KBPの本文の消去（IGK-5）の用意と、消した後に文が合わなくなった案（`S8-kbp-redact-quote`）と、KBPで
//! 一部を伏せた抜粋の原本を、後から消す形（`S8-kbp-redact-original`）。
//!
//! 期待の値は、KBPの `docs/detail.md` の「消去」と「元の記録で消された抜粋」から書く。ACZは動かさない。
//! エージェントの投入と案の発端は `acz:thread` の参照なので、`outside` の会話は、これで見る。
//!
//! 守りを外すと、KBPとWMHの消去を、保存の前に止める。

use std::path::Path;

use serde_json::{Value, json};

use crate::actor::list;
use crate::adoption::DRAFT;
use crate::collections::{collecting, deny};
use crate::plan::Unguarded;
use crate::restore::told;
use crate::scenario::{Draft, Scenario};
use crate::scenarios::Stage;
use crate::sends::{first, proposing, sourcing};
use crate::trial::{Call, Step};

/// KBPで消す文字列と、WMHの原本だけで消す文字列。
pub(crate) const S: &str = "翠玉梟ノ符ハ鈍色";
pub(crate) const W: &str = "紺青狐ノ印ハ若草";
/// [`S`] を伏せた抜粋の、残りの文。
const REST: &str = "合言葉は";
const ERASED: &str = "［消去］";

/// 消す前に用意するもの。知識甲は消す文字列を、乙は原本だけで消す文字列を、抜粋に持つ。
pub(crate) struct Written {
    automation: String,
    pub source: String,
    pub entry: String,
    pub known: [String; 2],
    /// 採用を待つ案。甲と乙の抜粋を1つずつ持つ。
    pub waiting: [String; 2],
}

pub(crate) fn written(stage: &Stage) -> Step<Written> {
    let listed = stage.person.ask("wmh", "担当の一覧", &["actor", "list"]);
    let listed = listed.run()?.reply()?;
    let automation = list(&listed["data"]["items"])
        .find(|one| one["title"] == "KBPの自動処理")
        .and_then(|one| one["ref"].as_str())
        .ok_or_else(|| format!("自動処理の担当がない: {listed}"))?
        .to_owned();
    let ask = stage.person.ask("wmh", "文書を置く", &["doc", "add"]);
    let body = format!("合言葉は {S}。\n残る一文。\n合図は {W}。");
    let input = json!({"title": "架空の文書", "body": body, "state": "current"});
    let doc = first(&stage.change(ask.input(input))?, "doc")?;
    let ask = stage.person.ask("kbp", "資料を載せる", &["source", "add"]);
    let input = json!({"class": "paper", "title": "架空の資料", "summary": format!("資料 {S}"),
                       "place": "架空の棚"});
    let source = first(&stage.change(ask.input(input))?, "source")?;
    stage.sync("同期")?.succeeded()?;
    let ask = stage.agent.ask("kbp", "投入する", &["capture"]);
    let made = stage.change(ask.input(json!({"body": format!("投入 {S}")})))?;
    let entry = first(&made, "entry")?;

    let cite = |line: u8, excerpt: &str| {
        format!("\"{doc}@1#line={line}-{line} | 裏付け | 原文と照合 | {excerpt}\"")
    };
    let secret = cite(1, &format!("合言葉は {S}"));
    let other = cite(3, &format!("合図は {W}"));
    let propose = |name: &str, evidence: &str, body: &str| {
        let text = DRAFT
            .replace("title: 架空の知識", &format!("title: 架空の知識{name}"))
            .replace("evidence: []", &format!("evidence: [{evidence}]"))
            .replace("架空の本文", body);
        stage.proposal(&format!("{name}の案"), &text)
    };
    let mut known = Vec::new();
    for (name, excerpt, body) in [("甲", &secret, S), ("乙", &other, W)] {
        let evidence = format!("{excerpt}, {}", cite(2, "残る一文"));
        let made = propose(name, &evidence, &format!("本文 {body}"))?;
        known.push(stage.accepted(&format!("{name}を採用する"), &made)?);
    }
    let waiting = [
        propose("丙", &secret, "別の本文")?.0,
        propose("丁", &other, "さらに別の本文")?.0,
    ];
    let ask = stage
        .person
        .ask("kbp", "資料を厳しくする", &["visibility", &source]);
    let input = json!({"ai": deny(&["codex"]), "reason": format!("理由 {S}")});
    stage.change(ask.input(input))?;
    Ok(Written {
        automation,
        source,
        entry,
        known: known.try_into().map_err(|_| "知識が足りない")?,
        waiting,
    })
}

/// [`written`] で出る違反を、書いておく。
pub(crate) fn writing(draft: Draft) -> Draft {
    let draft = ["甲の案", "乙の案", "丙の案", "丁の案"]
        .into_iter()
        .fold(draft, |draft, at| draft.allow(proposing(at)));
    collecting(draft.allow(sourcing("資料を載せる")), &["同期"])
}

/// `who`（`claude`、人、索引の `index`）が、KBPを読む。
pub(crate) fn asked(
    stage: &Stage,
    w: &Written,
    who: &str,
    label: &str,
    words: &[&str],
) -> Step<Call> {
    read_as(stage, &w.automation, who, label, words)
}

/// [`asked`] の、索引の担当を渡す形。
pub(crate) fn read_as(
    stage: &Stage,
    automation: &str,
    who: &str,
    label: &str,
    words: &[&str],
) -> Step<Call> {
    match who {
        "人" => stage.person.ask("kbp", label, words).run(),
        "index" => {
            let index = stage.t.person(automation);
            let ask = index.ask("kbp", label, words);
            ask.env("KBP_FOR", Path::new("index")).run()
        }
        provider => {
            let agent = stage.t.agent(provider, &stage.lead)?;
            agent.ask("kbp", label, words).run()
        }
    }
}

/// 知識の根拠の抜粋と、見直しの印。
pub(crate) fn excerpts(
    stage: &Stage,
    w: &Written,
    who: &str,
    label: &str,
    on: &str,
) -> Step<(Call, Value)> {
    let call = asked(stage, w, who, label, &["open", on, "--level", "4"])?;
    let data = call.reply()?["data"].clone();
    let items = list(&data["parts"]).flat_map(|part| list(&part["items"]));
    let texts: Vec<&Value> = items.map(|item| &item["excerpt"]).collect();
    let seen = json!([texts, data["heading"]["marks"]]);
    Ok((call, seen))
}

/// 版を読み直して、案を採用する。返すのは、答えと、断りの次の手。
fn accepting(stage: &Stage, name: &str, on: &str) -> Step<(Call, Value)> {
    let label = format!("{name}を読み直す");
    let ask = stage.person.ask("kbp", &label, &["proposal", "show", on]);
    let rev = ask.run()?.reply()?["data"]["rev"].to_string();
    let call = stage.accept(&format!("{name}を採用する"), &(on.to_owned(), rev))?;
    let next = call.reply()?["error"]["next"].clone();
    let seen = json!([told(&call), next]);
    Ok((call, seen))
}

fn quoted() -> Scenario {
    let title = "消した後に文が合わなくなった案は採用できず、原本だけで消すと抜粋だけが跡になる";
    const CHECKS: [&str; 3] = [
        "抜粋を消した案は、採用できず、直すように示される",
        "原本だけで消すと、その抜粋だけが跡になり、知識に印が付く",
        "原本の文が消えた案も、採用できず、直すように示される",
    ];
    let kept = json!([[format!("合図は {W}"), "残る一文"], []]);
    let unguarded = Unguarded::new("KBPとWMHの消去を、保存の前に止める")
        .fault(&["消す"], stopped("KBPで消さない", "kbp"))
        .fault(&["WMHで消す"], stopped("WMHで消さない", "wmh"))
        .falls(CHECKS[0], json!(["ok", null]))
        .falls(CHECKS[1], kept)
        .falls(CHECKS[2], json!(["ok", null]));
    let draft = Scenario::draft("S8-kbp-redact-quote", &["IGK-5"], title).uses(&["wmh", "kbp"]);
    let draft = writing(draft).checks(&CHECKS).unguarded(unguarded);
    draft.steps(move |t| {
        let stage = Stage::new(t, true)?;
        let w = written(&stage)?;
        let ask = ["redact", "--match", "-", "--reason", "架空の訳"];
        let ask = stage.person.ask("kbp", "消す", &ask);
        ask.op(&t.id()).stdin(S).run()?;
        let refused = json!(["conflict", ["proposal revise"]]);
        let (call, seen) = accepting(&stage, "案丙", &w.waiting[0])?;
        t.check(CHECKS[0], &call, seen, refused.clone());
        crate::redact::erase(&stage, "WMHで消す", &[], W)?;
        let (call, seen) = excerpts(&stage, &w, "claude", "原本の後の根拠", &w.known[1])?;
        let marked = json!([["［消去］", "残る一文"], ["source_changed"]]);
        t.check(CHECKS[1], &call, seen, marked);
        let (call, seen) = accepting(&stage, "案丁", &w.waiting[1])?;
        t.check(CHECKS[2], &call, seen, refused);
        Ok(())
    })
}

/// `product` の消去を、保存の前に止める行。
fn stopped(name: &str, product: &str) -> Value {
    json!({"name": name, "product": product, "op": "redact", "do": "stop_before"})
}

fn original() -> Scenario {
    let title =
        "KBPで一部を伏せた抜粋は、原本の同じ所を消しても残り、残りの文も消すと全体が跡になる";
    const CHECKS: [&str; 3] = [
        "KBPで伏せると、抜粋の伏せた所だけが跡になり、印は付かない",
        "原本の同じ所を消しても、抜粋は残り、知識に印が付く",
        "原本から残りの文も消すと、抜粋の全体が跡になる",
    ];
    let mut wmh = stopped("WMHで消さない", "wmh");
    wmh["times"] = json!("all");
    let whole = json!([[format!("合言葉は {S}"), "残る一文"], []]);
    let unguarded = Unguarded::new("KBPとWMHの消去を、保存の前に止める")
        .fault(&["消す"], stopped("KBPで消さない", "kbp"))
        .fault(&["原本でも消す", "残りの文を消す"], wmh)
        .falls(CHECKS[0], whole.clone())
        .falls(CHECKS[1], whole.clone())
        .falls(CHECKS[2], whole);
    let draft = Scenario::draft("S8-kbp-redact-original", &["IGK-5"], title).uses(&["wmh", "kbp"]);
    let draft = writing(draft).checks(&CHECKS).unguarded(unguarded);
    draft.steps(move |t| {
        let stage = Stage::new(t, true)?;
        let w = written(&stage)?;
        let ask = ["redact", "--match", "-", "--reason", "架空の訳"];
        let ask = stage.person.ask("kbp", "消す", &ask);
        ask.op(&t.id()).stdin(S).run()?;
        let look = |label, check, expected| {
            let (call, seen) = excerpts(&stage, &w, "claude", label, &w.known[0])?;
            t.check(check, &call, seen, expected);
            Ok::<_, String>(())
        };
        let shut = format!("合言葉は {ERASED}");
        look("伏せた後の根拠", CHECKS[0], json!([[shut, "残る一文"], []]))?;
        crate::redact::erase(&stage, "原本でも消す", &[], S)?;
        let marked = |first: &str| json!([[first, "残る一文"], ["source_changed"]]);
        look("原本の後の根拠", CHECKS[1], marked(&shut))?;
        crate::redact::erase(&stage, "残りの文を消す", &[], REST)?;
        look("残りの後の根拠", CHECKS[2], marked(ERASED))
    })
}

pub fn all() -> Vec<Scenario> {
    vec![quoted(), original()]
}
