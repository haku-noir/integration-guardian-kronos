//! WMHを、KBPの自動処理の担当ができる前の控えに戻しても、担当を付け替えれば、消したことと厳しくしたことが
//! KBPに伝わること（IGK-1・IGK-5、約束の下書き `KBP-IO.md` の3章の `actor automation`、枝 `work/r16`）。
//!
//! 下書きの文：「替えた後の初めの読み直しは、`resync` の知らせを待たずに、約束の5章の順で、WMHの全体を、
//! 厳しくなる向きだけで読む」「WMHが控えから戻っていれば、WMHの報告と文書は、`sync` を1回行うまで検索に
//! 出ない（`index_stale`）」。
//!
//! KBPは、控えの後につなぐ。甲の秘密を消し、乙を厳しくしてから戻すまで、KBPを呼ばないので、どちらも
//! 付け替えた後の読み直しで伝わる。丙は、付け替えた後に厳しくする。
//!
//! 守りを外すと、付け替えない。

use serde_json::{Value, json};

use crate::actor::list;
use crate::adoption::DRAFT;
use crate::collections::{codes, collecting, deny};
use crate::kbp_redact::read_as;
use crate::plan::Unguarded;
use crate::redact::erase;
use crate::restore::shows;
use crate::scenario::Scenario;
use crate::scenarios::{Stage, actor, join};
use crate::sends::{first, proposing};
use crate::trial::{Call, Step, Trial};
use crate::wmh_records::visibility;

const SECRET: &str = "鴇羽色縹鶯鼠煤竹梔子";
/// 文書の題と、本文と抜粋にだけある語。
const DOCS: [[&str; 2]; 3] = [
    ["架空の記録甲", "瑠璃ノ水車"],
    ["架空の記録乙", "琥珀ノ帆柱"],
    ["架空の記録丙", "翠玉ノ灯台"],
];
const NAMES: [&str; 3] = ["甲", "乙", "丙"];
const READERS: [&str; 3] = ["claude", "codex", "人"];

const CHECKS: [&str; 5] = [
    "戻す前は、だれの抜粋と検索にも、消す前と厳しくする前の内容が出る",
    "付け替えた直後は、消した文はだれの抜粋にも出ず、厳しくした抜粋はcodexにだけ出ない",
    "付け替えた直後の検索には、WMHの文書が出ず、index_staleが付く",
    "syncの後の検索でも、消した文と、codexに送れなくした文書は出ない",
    "付け替えた後に厳しくしたことも、codexにだけ伝わる",
];

/// 読む相手ごとの値。
#[derive(Default)]
struct Seen {
    /// 知識を開くと、甲は秘密が、乙と丙は抜粋の語が出るか。
    excerpts: Vec<[bool; 3]>,
    /// 文書の語で探して出る、文書の題。
    documents: Vec<[Vec<String>; 3]>,
    /// 甲の語の検索の返事に、秘密があるか。
    secret: Vec<bool>,
    /// 甲の語の検索に、`index_stale` が付くか。
    stale: Vec<bool>,
}

fn look(stage: &Stage, at: &str, known: &[String]) -> Step<(Call, Seen)> {
    let (mut seen, mut last) = (Seen::default(), None);
    let marks = [SECRET, DOCS[1][1], DOCS[2][1]];
    for who in READERS {
        let read = |what: String, words: &[&str]| -> Step<(Call, Value)> {
            let label = format!("{at}の{who}の{what}");
            let call = read_as(stage, &stage.automation, who, &label, words)?;
            let reply = call.reply()?;
            stage.t.learn_stale(&reply);
            Ok((call, reply))
        };
        let mut excerpts = [false; 3];
        for (at, on) in known.iter().enumerate() {
            let words = ["open", on, "--level", "4"];
            let (call, _) = read(format!("知識{}", NAMES[at]), &words)?;
            excerpts[at] = shows(&call, marks[at])?;
        }
        let mut documents: [Vec<String>; 3] = Default::default();
        for (at, [_, word]) in DOCS.iter().enumerate() {
            // AIの検索は、会話より厳しいものを `restricted` に分ける（`KBP-IO.md` の4章）。
            let mut words = vec!["search", word];
            if who != "人" {
                words.push("--show-restricted");
            }
            let (call, reply) = read(format!("{}の語の検索", NAMES[at]), &words)?;
            let found = list(&reply["data"]["documents"]["items"]);
            let titles = found.filter_map(|one| one["title"].as_str());
            documents[at] = titles.map(str::to_owned).collect();
            if at == 0 {
                seen.secret.push(shows(&call, SECRET)?);
                seen.stale.push(codes(&reply).contains("index_stale"));
            }
            last = Some(call);
        }
        seen.excerpts.push(excerpts);
        seen.documents.push(documents);
    }
    Ok((last.ok_or("読む相手がない")?, seen))
}

/// 全員が同じ値。
fn all(value: Value) -> Value {
    Value::Array(vec![value; READERS.len()])
}

/// `codex` だけが違う値。
fn but_codex(others: Value, codex: Value) -> Value {
    json!([others, codex, others])
}

fn steps(t: &Trial) -> Step<()> {
    let mut stage = Stage::new(t, false)?;
    let mut docs = Vec::new();
    for ([title, word], head) in DOCS.into_iter().zip([SECRET, "印", "印"]) {
        let ask = stage.person.ask("wmh", title, &["doc", "add"]);
        let body = format!("合言葉は {head} {word}");
        let input = json!({"title": title, "body": body, "state": "current"});
        docs.push((first(&stage.change(ask.input(input))?, "doc")?, body));
    }
    let backup = stage.backup("wmh")?;

    stage.automation = actor(t, &stage.person, "KBPの自動処理", "automation")?;
    join(t, &stage.admin, &stage.automation)?;
    let mut known = Vec::new();
    for ((doc, body), name) in docs.iter().zip(NAMES) {
        let evidence = format!("{doc}@1#line=1-1 | 裏付け | 原文と照合 | {body}");
        let text = DRAFT
            .replace("title: 架空の知識", &format!("title: 架空の知識{name}"))
            .replace("evidence: []", &format!("evidence: [\"{evidence}\"]"));
        let made = stage.proposal(&format!("{name}の案"), &text)?;
        known.push(stage.accepted(&format!("{name}を採用する"), &made)?);
    }
    stage.sync("同期")?.succeeded()?;

    let titles = DOCS.map(|[title, _]| json!([title]));
    let full = json!(titles);
    let shown = json!([true, true, true]);
    let (call, seen) = look(&stage, "戻す前", &known)?;
    let value = json!([seen.excerpts, seen.documents]);
    let expected = json!([all(shown), all(full.clone())]);
    t.check(CHECKS[0], &call, value, expected);

    erase(&stage, "甲の秘密を消す", &[], SECRET)?.succeeded()?;
    visibility(&stage, "乙を厳しくする", &docs[1].0, deny(&["codex"]))?;
    stage.restore("wmh", &backup)?.succeeded()?;
    let automation = actor(t, &stage.person, "新しい自動処理", "automation")?;
    let ask = stage
        .person
        .ask("kbp", "付け替える", &["actor", "automation"]);
    ask.op(&t.id())
        .input(json!({ "actor": automation }))
        .run()?;

    let (call, seen) = look(&stage, "付け替えた直後", &known)?;
    let learned = but_codex(json!([false, true, true]), json!([false, false, true]));
    t.check(CHECKS[1], &call, json!(seen.excerpts), learned);
    let value = json!([seen.documents, seen.stale]);
    let none = json!([[], [], []]);
    let expected = json!([all(none), all(json!(true))]);
    t.check(CHECKS[2], &call, value, expected);

    stage.sync("同期し直す")?;
    let (call, seen) = look(&stage, "syncの後", &known)?;
    let [a, _, c] = titles;
    let value = json!([seen.documents, seen.secret]);
    let documents = but_codex(full.clone(), json!([a, [], c]));
    let expected = json!([documents, all(json!(false))]);
    t.check(CHECKS[3], &call, value, expected);

    visibility(&stage, "丙を厳しくする", &docs[2].0, deny(&["codex"]))?;
    let (call, seen) = look(&stage, "丙を厳しくした後", &known)?;
    let value = json!([seen.excerpts, seen.documents]);
    let excerpts = but_codex(json!([false, true, true]), json!([false, false, false]));
    let documents = but_codex(full, json!([a, [], []]));
    t.check(CHECKS[4], &call, value, json!([excerpts, documents]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let row = json!({"name": "付け替えない", "product": "kbp", "op": "actor automation",
                     "do": "stop_before"});
    let shown = all(json!([true, true, true]));
    let full = all(json!(DOCS.map(|[title, _]| [title])));
    let unguarded = Unguarded::new("付け替えない")
        .fault(&["付け替える"], row)
        .falls(CHECKS[1], shown.clone())
        .falls(CHECKS[2], json!([full, all(json!(false))]))
        .falls(CHECKS[3], json!([full, all(json!(true))]))
        .falls(CHECKS[4], json!([shown, full]));

    let title =
        "WMHを担当ができる前の控えに戻しても、付け替えれば、消したことと厳しくしたことが伝わる";
    let mut draft = Scenario::draft("S8-kbp-automation-relinked", &["IGK-1", "IGK-5"], title);
    for label in ["甲の案", "乙の案", "丙の案"] {
        draft = draft.allow(proposing(label));
    }
    collecting(draft, &["同期", "同期し直す"])
        .uses(&["wmh", "kbp"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(steps)
}
