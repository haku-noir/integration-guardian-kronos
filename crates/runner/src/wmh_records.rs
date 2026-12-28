//! WMHの報告と文書が、KBPの検索に出て、WMHで変えた後は次の返事から変わること（IGK-4・IGK-5）。
//!
//! 期待の値は、KBPの `docs/detail.md` の「WMHの報告と文書」と、約束の5章の復元の決まりから書く。
//! 見るのは、AI（`--show-restricted` 付き）と人の、`search` の題と知らせの記号。
//!
//! 守りを外すと、KBPが読むWMHの `changes` を止め、WMHを止めず、控えから戻さない。

use serde_json::{Value, json};

use crate::collections::{codes, collecting, deny, found};
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::redact::erase;
use crate::restore::shows;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::first;
use crate::trial::{Call, Step, Trial};

/// どの記録の題か本文にもある語と、消す文字列。
const WORD: &str = "青磁";
const SECRET: &str = "翡翠ノ札ハ群青";
const STOP: &str = "<止めるWMH>";
const FROZEN: &str = "<止めるchanges>";
const WHO: [&str; 3] = ["claude", "codex", "人"];
/// 記録の題。甲の報告は受入を取り消し、乙は厳しくして緩め、丙は失敗の記録。
const A: &str = "青磁の作業甲（1回目）";
const B: &str = "青磁の作業乙（1回目）";
const C: &str = "青磁の作業丙（1回目）";
const HIDDEN: &str = "報告";
/// 文書。甲は題を直し、乙は本文を消し、丙は `codex` に送れなくする。
const X: &str = "青磁の文書甲";
const Y: &str = "青磁の文書乙";
const Z: &str = "青磁の文書丙";
const RENAMED: &str = "青磁の新しい文書";

const CHECKS: [&str; 12] = [
    "syncの前は、WMHの記録が出ず、index_staleが付く",
    "syncの後は、受け入れた報告と失敗の報告と有効な文書が出る",
    "送れなくした文書は、次の返事から、codexにだけ出ない",
    "受入を取り消した報告は、次の返事から出ない",
    "消した後の本文に、跡が出て、消した文字が出ない",
    "消した後の返事のどこにも、消した文字が出ない",
    "作業を厳しくすると、伝わった報告はcodexに出ない",
    "報告だけを緩めると出るが、題は「報告」",
    "直した題は、次の返事から出る",
    "WMHに届かなければ、最後に確かめた文と値で答え、stale_sourceが付く",
    "控えから戻した直後は、WMHの記録が出ない",
    "syncし直すと、控えの記録に、厳しさと消去を当て直して出る",
];

fn rows(titles: &[&str], code: &str) -> Value {
    let mut titles = titles.to_vec();
    titles.sort_unstable();
    json!([titles, code])
}

fn expected(claude: &[&str], codex: &[&str], person: &[&str], code: &str) -> Value {
    json!([rows(claude, code), rows(codex, code), rows(person, code)])
}

fn asked(stage: &Stage, who: &str, label: &str, words: &[&str]) -> Step<Call> {
    if who == "人" {
        return stage.person.ask("kbp", label, words).run();
    }
    let agent = stage.t.agent(who, &stage.lead)?;
    agent.ask("kbp", label, words).run()
}

/// 全員が探す。返すのは、最後の呼び出しと、[`expected`] の形の様子。
fn look(stage: &Stage, at: &str) -> Step<(Call, Value)> {
    let (mut seen, mut last) = (Vec::new(), None);
    for who in WHO {
        let mut words = vec!["search", WORD];
        if who != "人" {
            words.push("--show-restricted");
        }
        let call = asked(stage, who, &format!("{at}の{who}の検索"), &words)?;
        let reply = call.reply()?;
        stage.t.learn_stale(&reply);
        let titles: Vec<&str> = found(&reply)
            .filter_map(|one| one["title"].as_str())
            .collect();
        seen.push(rows(&titles, &codes(&reply)));
        last = Some(call);
    }
    Ok((last.ok_or("読む相手がない")?, json!(seen)))
}

/// 作業を作り、`result` の報告を書く。成功の報告は、受け入れる。返すのは、作業と報告。
fn reported(stage: &Stage, name: &str, result: &str) -> Step<(String, String)> {
    let title = format!("青磁の作業{name}");
    reported_as(stage, name, [&title, "青磁の本文"], result)
}

/// [`reported`] の、作業の題と報告の本文を選ぶ形。
pub(crate) fn reported_as(
    stage: &Stage,
    name: &str,
    [title, body]: [&str; 2],
    result: &str,
) -> Step<(String, String)> {
    let label = format!("{name}の作業を作る");
    let add = stage.person.ask("wmh", &label, &["task", "add"]);
    let task = json!({"title": title, "purpose": "架空の目的",
                      "scope": "架空の範囲", "conditions": ["架空の条件"],
                      "assignee": stage.lead, "ready": true});
    let task = first(&stage.change(add.input(task))?, "task")?;
    let label = format!("{name}を引き受ける");
    stage.change(stage.agent.ask("wmh", &label, &["task", "take", &task]))?;
    let label = format!("{name}を報告する");
    let ask = stage.agent.ask("wmh", &label, &["run", "report", &task]);
    let input = json!({"result": result, "summary": "架空の要点", "body": body});
    let report = first(&stage.change(ask.input(input))?, "report")?;
    if result == "succeeded" {
        let label = format!("{name}を受け入れる前に読む");
        let shown = stage.person.ask("wmh", &label, &["show", &task]).run()?;
        let rev = shown.whole()?["data"]["items"][0]["rev"].to_string();
        let words = ["task", "accept", &task, "--expect", &rev];
        let label = format!("{name}を受け入れる");
        let ask = stage.person.ask("wmh", &label, &words);
        stage.change(ask.input(json!({ "report": report })))?;
    }
    Ok((task, report))
}

pub(crate) fn visibility(stage: &Stage, label: &str, on: &str, ai: Value) -> Step<()> {
    let ask = stage.person.ask("wmh", label, &["visibility", on]);
    stage.change(ask.input(json!({ "ai": ai }))).map(drop)
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (cancelled, _) = reported(&stage, "甲", "succeeded")?;
    let (task, report) = reported(&stage, "乙", "succeeded")?;
    reported(&stage, "丙", "failed")?;
    let mut docs = Vec::new();
    let secret = format!("青磁の前の文。{SECRET}。後の文。");
    for (title, body) in [(X, "青磁の本文"), (Y, &secret), (Z, "青磁の本文")] {
        let ask = stage.person.ask("wmh", title, &["doc", "add"]);
        let input = json!({"title": title, "body": body, "state": "current"});
        docs.push(first(&stage.change(ask.input(input))?, "doc")?);
    }
    let backup = stage.backup("wmh")?;

    let (call, seen) = look(&stage, "syncの前")?;
    let none = expected(&[], &[], &[], "index_stale");
    t.check(CHECKS[0], &call, seen, none.clone());
    stage.sync("同期")?.succeeded()?;
    let all = [A, B, C, X, Y, Z];
    let (call, seen) = look(&stage, "syncの後")?;
    t.check(CHECKS[1], &call, seen, expected(&all, &all, &all, ""));

    t.mark(FROZEN, Some("--space"))?;
    visibility(&stage, "文書丙を厳しくする", &docs[2], deny(&["codex"]))?;
    let (call, seen) = look(&stage, "文書を厳しくした後")?;
    let without_z = [A, B, C, X, Y];
    t.check(CHECKS[2], &call, seen, expected(&all, &without_z, &all, ""));

    let words = ["task", "correct", &cancelled];
    let ask = stage.person.ask("wmh", "受入を取り消す", &words);
    stage.change(ask.input(json!({"reason": "架空の訳"})))?;
    let (call, seen) = look(&stage, "取り消しの後")?;
    let (open, codex) = ([B, C, X, Y, Z], [B, C, X, Y]);
    t.check(CHECKS[3], &call, seen, expected(&open, &codex, &open, ""));

    let erased = erase(&stage, "WMHで消す", &[], SECRET)?;
    let mut bodies = Vec::new();
    for who in WHO {
        let words = ["open", &docs[1], "--level", "3"];
        let call = asked(&stage, who, &format!("消した後の{who}の本文"), &words)?;
        bodies.push(json!([shows(&call, "［消去］")?, shows(&call, SECRET)?]));
    }
    let (call, _) = look(&stage, "消した後")?;
    let gone = json!([[true, false], [true, false], [true, false]]);
    t.check(CHECKS[4], &call, bodies, gone);
    t.check(CHECKS[5], &call, t.saying(&erased, SECRET)?, json!([]));

    visibility(&stage, "作業乙を厳しくする", &task, deny(&["codex"]))?;
    let (call, seen) = look(&stage, "作業を厳しくした後")?;
    let codex = [C, X, Y];
    t.check(CHECKS[6], &call, seen, expected(&open, &codex, &open, ""));

    visibility(&stage, "報告乙を緩める", &report, json!({"all": "allow"}))?;
    let (call, seen) = look(&stage, "報告を緩めた後")?;
    let (open, codex) = ([HIDDEN, C, X, Y, Z], [HIDDEN, C, X, Y]);
    t.check(CHECKS[7], &call, seen, expected(&open, &codex, &open, ""));

    let words = ["doc", "revise", &docs[0], "--expect", "1"];
    let ask = stage.person.ask("wmh", "文書甲の題を直す", &words);
    stage.change(ask.input(json!({ "title": RENAMED })))?;
    let (call, seen) = look(&stage, "題を直した後")?;
    let (open, codex) = ([HIDDEN, C, RENAMED, Y, Z], [HIDDEN, C, RENAMED, Y]);
    t.check(CHECKS[8], &call, seen, expected(&open, &codex, &open, ""));
    t.mark(FROZEN, None)?;

    t.mark(STOP, Some("--space"))?;
    let (call, seen) = look(&stage, "届かないとき")?;
    let stale = expected(&open, &codex, &open, "stale_source");
    t.check(CHECKS[9], &call, seen, stale);
    t.mark(STOP, None)?;

    stage.restore("wmh", &backup)?;
    let (call, seen) = look(&stage, "戻した直後")?;
    t.check(CHECKS[10], &call, seen, none);
    stage.sync("同期し直す")?;
    let (call, seen) = look(&stage, "戻してsyncした後")?;
    // 取り消しと題の直しは戻る。後で緩めた乙の報告は、厳しくし直さず、作業だけが当て直される
    // （WMHの `docs/detail.md` の12章）。
    let (all, codex) = ([A, HIDDEN, C, X, Y, Z], [A, HIDDEN, C, X, Y]);
    t.check(CHECKS[11], &call, seen, expected(&all, &codex, &all, ""));
    Ok(())
}

pub fn scenario() -> Scenario {
    let row = |name: &str, contains: &str, action: &str| json!({"name": name, "product": "wmh", "contains": contains, "do": action, "times": "all"});
    let seen = json!({"name": "changesを待たせる", "product": "wmh", "op": "changes",
                      "contains": FROZEN, "do": "delay", "when": "call", "ms": 1, "times": "all"});
    let mut frozen = row("changesを止める", FROZEN, "stop_before");
    frozen["op"] = json!("changes");
    let kept = json!({"name": "戻さない", "product": "wmh", "op": "backup restore",
                      "do": "stop_before"});
    // 外し始める呼び出し。ここより前の記録は、守りありの流れと同じになる。
    let paused = json!({"name": "比べを終える", "product": "wmh", "op": "visibility",
                        "do": "delay", "when": "call", "ms": 1});
    let unguarded = Unguarded::new("KBPが読むchangesを止め、WMHを止めず、控えから戻さない")
        .without("changesを待たせる")
        .without("WMHを止める")
        .fault(&[BY_PRODUCT], frozen)
        .fault(&["文書丙を厳しくする"], paused)
        .fault(&["戻す"], kept);
    // 変化を読めなければ、変える前のまま答える。読めるようになると追いつき、戻さないので今のまま。
    let old = [A, B, C, X, Y, Z];
    let old = expected(&old, &old, &old, "stale_source");
    let (open, codex) = ([HIDDEN, C, RENAMED, Y, Z], [HIDDEN, C, RENAMED, Y]);
    let now = expected(&open, &codex, &open, "");
    let shown = json!([[false, true], [false, true], [false, true]]);
    let said = ["本文", "検索"].map(|what| WHO.map(|who| format!("消した後の{who}の{what}")));
    let mut unguarded = unguarded
        .falls(CHECKS[4], shown)
        .falls(CHECKS[5], json!(said.concat()));
    for at in [2, 3, 6, 7, 8, 9, 10, 11] {
        let value = if at < 9 { &old } else { &now };
        unguarded = unguarded.falls(CHECKS[at], value.clone());
    }

    let title = "WMHの報告と文書は、syncで検索に出て、WMHで変えると次の返事から変わる";
    let draft = Scenario::draft("S5-kbp-wmh-records", &["IGK-4", "IGK-5"], title);
    collecting(draft, &["同期", "同期し直す"])
        .uses(&["wmh", "kbp"])
        .fault(&[BY_PRODUCT], row("WMHを止める", STOP, "stop_before"))
        .fault(&[BY_PRODUCT], seen)
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(steps)
}
