//! 検索の返事から、送れないものがあると分からないか（S4、IGK-4、約束の1章と4章、`KBP-IO.md` の4章）。
//!
//! 題や参照が出ないだけでは足りないので、送れないものを足す前と後で、返事の全体を比べる。見えるものと結ばれて
//! いない、送れないものだけを足す。守りを外すと、読む相手が、送れるプロバイダに替わる。
//!
//! ここでは、並びも語の分け方も、足す前と同じかだけを見る。並びの期待は、`search_order_kbp.rs` にある。

use serde_json::{Value, json};

use crate::actor::{Agent, SPACE};
use crate::adoption::DRAFT;
use crate::collections::{PARTS, Shelf, collecting, rules};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{proposing, sourcing};
use crate::trial::{Call, Step, Trial};

/// 送れないものを足した後の呼び出しにだけ当たるように、替える印。
const AFTER: &str = "<足した後>";
/// 送れないものの、題に入れる語と、本文に入れる語。
const TITLE: &str = "封印の青磁の釉薬の窯出し";
const BODY: &str = "青磁の窯の琥珀鯨ノ鑰。鳳凰木。";

/// 呼び出しの名前と、検索に渡すもの。`$` の付いた名前は、前の返事の、続きの位置に替える。
#[rustfmt::skip]
const ROWS: [(&str, &[&str]); 12] = [
    ("一つの語", &["青磁"]),
    ("二つの語", &["青磁 窯"]),
    // 文の全体があるのは、送れないものだけ。見えるものは、語を分けると当たる。
    ("分かれる文", &["青磁の釉薬の窯出し"]),
    ("送れないものだけの語", &["鳳凰木"]),
    ("送れない同義語", &["せいじ"]),
    ("全部", &["青磁", "--all"]),
    ("取り込み元で絞る", &["青磁", "--collection", "公開集"]),
    ("種類で絞る", &["青磁", "--class", "document"]),
    ("知識の初め", &["青磁", "--in", "knowledge", "--limit", "1"]),
    ("知識の続き", &["青磁", "--in", "knowledge", "--limit", "1", "--after", "$knowledge"]),
    ("文書の初め", &["青磁", "--in", "documents", "--limit", "1"]),
    ("文書の続き", &["青磁", "--in", "documents", "--limit", "1", "--after", "$documents"]),
];
/// 送れないものを足す所。
const STEPS: [&str; 2] = ["別に足した後", "同じリポジトリに足した後"];
const CHECKS: [&str; 3] = [
    "足す前と違う返事",
    "送れないものの出た返事",
    // 何も見つからないから同じ、ではないこと。
    "見えるものの出た返事",
];

pub fn all() -> Vec<Scenario> {
    let title = "送れない資料、知識、同義語、文書を足しても、検索の返事が、足す前と同じ";
    let after = STEPS.map(|step| ROWS.map(|(name, _)| &*format!("{name}（{step}）").leak()));
    let row = json!({"name": "読む相手を替える", "product": "kbp", "op": "search", "contains": AFTER,
                     "times": "all", "do": "rewrite_call",
                     "env": {"set": {"KBP_FOR": "ai:claude"}, "remove": ["KBP_AI"]}});
    let about = "足した後の読む相手を、送れるプロバイダに替え、会話の値のファイルを外す";
    let unguarded = Unguarded::new(about)
        .fault(&after.concat(), row)
        .falls(CHECKS[0], both(json!(ROWS.map(|row| row.0))))
        .falls(
            CHECKS[1],
            json!({STEPS[0]: leaks(false), STEPS[1]: leaks(true)}),
        );
    let draft = Scenario::draft("S4-search-kbp", &["IGK-4"], title).uses(&["wmh", "kbp"]);
    let made = VISIBLE.iter().map(|one| one.0).chain([SEALED]);
    let draft = made.fold(draft, |draft, at| draft.allow(proposing(at)));
    let draft = draft
        .allow(sourcing("見える資料"))
        .allow(sourcing("送れない資料"));
    let draft = collecting(draft, &COLLECTING);
    vec![draft.checks(&CHECKS).unguarded(unguarded).steps(play)]
}

/// 見える知識の、呼び出しの名前、題、本文。
const VISIBLE: [(&str, &str, &str); 3] = [
    ("見える知識一", "青磁の釉薬", "薄く塗る。"),
    ("見える知識二", "白磁の窯", "青磁より低い温度の窯。"),
    ("見える知識三", "三つ目の知識", "青磁と窯の話。"),
];
const SEALED: &str = "送れない知識";
#[rustfmt::skip]
const COLLECTING: [&str; 6] = ["公開集の登録", "初めに読む", "別集の登録", "別集を読む", "対照を読む", "同じ所を読む"];

/// 足す前の返事に、見えるものが出た欄。語を分けて探したときは、そう示す（約束の6章）。
#[rustfmt::skip]
const SHOWN: [(&str, &str); 12] = [
    ("一つの語", "知文"), ("二つの語", "知文"), ("分かれる文", "知文一部だけ"),
    ("送れないものだけの語", ""), ("送れない同義語", ""), ("全部", "知文"),
    ("取り込み元で絞る", "文"), ("種類で絞る", "文"), ("知識の初め", "知"), ("知識の続き", "知"),
    ("文書の初め", "文"), ("文書の続き", "文"),
];

fn both(value: Value) -> Value {
    json!({STEPS[0]: value, STEPS[1]: value})
}

/// 守りを外したときに出るもの。続きの2つは、足す前の位置が使えないか、前の頁に出た後なので、入らない。
/// 絞った取り込み元に送れない文書があるのは、`inside` のときだけ。
fn leaks(inside: bool) -> Value {
    let kept = |name: &&str| !name.ends_with("続き") && (inside || *name != "取り込み元で絞る");
    let names = ROWS.iter().map(|row| row.0).filter(kept);
    names.map(|name| (name, json!("題参照文"))).collect()
}

/// 表の全部を引いた返事と、欄ごとの続きの位置。
type Read = (Vec<(Call, Value)>, [String; 2]);

/// `next` は、使う続きの位置。なければ、今の返事のものを使う。
fn read(t: &Trial, codex: &Agent, when: &str, next: Option<&[String; 2]>) -> Step<Read> {
    let (mut replies, mut now) = (Vec::new(), [String::new(), String::new()]);
    for (name, words) in ROWS {
        let given = next.unwrap_or(&now).clone();
        let words = words.iter().map(|word| match *word {
            "$knowledge" => given[0].as_str(),
            "$documents" => given[1].as_str(),
            word => word,
        });
        let words: Vec<&str> = ["search"].into_iter().chain(words).collect();
        let call = codex
            .ask("kbp", &format!("{name}（{when}）"), &words)
            .run()?;
        let mut reply = call.reply()?;
        for (at, part) in now.iter_mut().zip(PARTS) {
            // 参照から作られていて、毎回変わる。
            if let Some(next) = reply["data"][part]["next"].as_str() {
                t.learn(next);
                if at.is_empty() {
                    *at = next.to_owned();
                }
            }
        }
        if let Some(data) = reply["data"].as_object_mut() {
            // 索引を読んだ時刻は、読み直すたびに変わる。
            data.remove("indexed_at");
        }
        replies.push((call, reply));
    }
    Ok((replies, now))
}

/// コミットが進めば必ず変わる、参照の番号と、文書の続きの位置を除いた返事。
fn level(reply: &Value, commit: &str) -> Step<Value> {
    let text = reply.to_string().replace(commit, "今のコミット");
    let mut reply: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if reply["data"]["documents"]["next"].is_string() {
        reply["data"]["documents"]["next"] = json!("ある");
    }
    Ok(reply)
}

fn play(t: &Trial) -> Step<()> {
    let stage = &Stage::new(t, true)?;
    for (label, title, text) in VISIBLE {
        let draft = DRAFT
            .replace("架空の知識", title)
            .replace("架空の本文", text);
        let draft = draft.replace("[架空]", "[青磁]");
        stage.accepted(&format!("{label}の採用"), &stage.proposal(label, &draft)?)?;
    }
    stage.paper("見える資料", "青磁の本", "釉薬の古い本", &[])?;
    let pages = [
        ("docs/一.md", "# 青磁の釉薬\n\n薄く塗る。\n"),
        ("docs/二.md", "# 白磁の窯\n\n青磁より低い温度の窯。\n"),
        ("docs/三.md", "# 三つ目の文書\n\n青磁と窯の話。\n"),
    ];
    let open = &Shelf::lay(t.place, "公開集", &pages)?;
    let inside = rules(&[("docs/s/**", &["codex"]), ("docs/**", &[])]);
    stage.collect("公開集の登録", open, &[], inside)?;
    stage.sync("初めに読む")?.succeeded()?;
    let codex = &t.agent("codex", &stage.lead)?;
    let (before, next) = read(t, codex, "足す前", None)?;

    let page = format!("# {TITLE}\n\n{BODY}\n");
    let paper = stage.paper("送れない資料", TITLE, BODY, &["codex"])?;
    let words = "words:\n  - {\"topic\": \"青磁\", \"add\": [\"せいじ\"]}\nshow: []";
    let draft = DRAFT
        .replace("架空の知識", TITLE)
        .replace("架空の本文", BODY);
    let draft = draft.replace("[架空]", "[青磁]").replace("show: []", words);
    let draft = draft.replace("basis: []", &format!("basis: [{paper}@1]"));
    let known = stage.accepted("送れない知識の採用", &stage.proposal(SEALED, &draft)?)?;
    let other = &Shelf::lay(t.place, "別集", &[("docs/四.md", &page)])?;
    stage.collect("別集の登録", other, &["codex"], rules(&[("docs/**", &[])]))?;
    stage.sync("別集を読む")?.succeeded()?;
    t.mark(AFTER, Some(SPACE))?;
    let (after, _) = read(t, codex, STEPS[0], Some(&next))?;
    t.mark(AFTER, None)?;

    // 文書を足すとコミットが進み、見える文書の参照も変わる。型に当たらないファイルを足したときと比べる。
    let aside = open.change(&[("src/五.txt", Some("架空"))])?;
    stage.sync("対照を読む")?.succeeded()?;
    let (control, _) = read(t, codex, "対照", None)?;
    let inner = open.change(&[("docs/s/六.md", Some(&page))])?;
    stage.sync("同じ所を読む")?.succeeded()?;
    t.mark(AFTER, Some(SPACE))?;
    let (within, _) = read(t, codex, STEPS[1], None)?;

    let sealed = [paper, known].map(|on| on.rsplit('/').next().unwrap_or_default().to_owned());
    let refs = [&sealed[..], &[other.id()?, "docs/s/".into()]].concat();
    let (mut differ, mut leaks, mut shown) = (json!({}), json!({}), json!({}));
    let pairs = [(STEPS[0], &before, &after), (STEPS[1], &control, &within)];
    for (step, old, new) in pairs {
        let (mut others, mut seen) = (Vec::new(), json!({}));
        for ((name, _), (old, new)) in ROWS.iter().zip(old.iter().zip(new)) {
            let same = match step == STEPS[0] {
                true => old.1 == new.1,
                false => level(&old.1, &aside)? == level(&new.1, &inner)?,
            };
            others.extend((!same).then_some(*name));
            let told = new.0.text();
            let parts = [
                ("題", told.contains("封印")),
                ("参照", refs.iter().any(|on| told.contains(on))),
                ("文", told.contains("琥珀鯨")),
            ];
            let parts: String = parts.iter().filter(|one| one.1).map(|one| one.0).collect();
            if !parts.is_empty() {
                seen[name] = json!(parts);
            }
        }
        (differ[step], leaks[step]) = (json!(others), seen);
    }
    for ((name, _), (_, reply)) in ROWS.iter().zip(&before) {
        let part = [("knowledge", "知"), ("documents", "文")];
        let part = part
            .map(|(part, name)| [name, ""][usize::from(reply["data"][part]["items"] == json!([]))]);
        let some = ["", "一部だけ"][usize::from(reply["data"]["partial"] == true)];
        shown[name] = json!(part.concat() + some);
    }
    let call = &within[0].0;
    t.check(CHECKS[0], call, differ, both(json!([])));
    t.check(CHECKS[1], call, leaks, both(json!({})));
    t.check(CHECKS[2], call, shown, Value::from_iter(SHOWN));
    Ok(())
}
