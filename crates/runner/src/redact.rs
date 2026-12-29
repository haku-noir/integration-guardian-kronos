//! 本文を消すシナリオ（約束の3章と5章）。
//!
//! 消えたことは、返事（`Trial::saying`）と、製品が書いたファイルの中身（`Trial::holding`）の両方で見る。
//!
//! **当て直しだけを外すことは、できない。** 代わりに、戻す写しに秘密が残っていたことを見る。

use serde_json::{Value, json};

use crate::actor::{list, named};
use crate::plan::Unguarded;
use crate::restore::{numbers, shows, stopped, text, told};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::trial::{Call, Step};
use crate::wmh::{bare, kind};

/// 架空の秘密。3文字ずつに切っても、ふつうの文に当たらない。
pub(crate) const SECRET: &str = "琥珀鯨ノ鑰ハ檸檬色";
const DB: &str = "data/cosmos/main/underworld/wmh.sqlite3";
const BACKUP: &str = "data/cosmos/main/underworld/backups/wmh-*.sqlite3";
const COPY: &str = "copies/1/wmh-*.sqlite3";

const CHECKS: [&str; 15] = [
    "消す前に残るファイル",
    "消した答え",
    "消した所と数",
    "消した変化",
    // 並びは、秘密が出る所と、残りの文が読めるか。
    "消した後の返事",
    "消した後に残るファイル",
    "中の控えから戻した答え",
    "中の控えから戻した後の返事",
    "中の控えから戻した後に残るファイル",
    "戻す写しに、秘密が残っている",
    "外の写しから戻した答え",
    "当て直した変化",
    "外の写しから戻した後の返事",
    "外の写しから戻した後に残るファイル",
    // 控えの中も消してあり、当て直すものはない。それでも、消したことは知らせる。
    "中の控えから戻した後の変化",
];

pub fn all() -> Vec<Scenario> {
    vec![restored(), counted(), resent(), missed()]
}

/// 控えの後に消した本文は、戻しても出てこない。
fn restored() -> Scenario {
    let title = "作業と報告に書いた秘密を、控えの後に消し、中の控えと、外の写しから戻す";
    let (seen, gone) = (
        json!([["show", "find", "書き出し"], true]),
        json!([[], true]),
    );
    let left = json!([COPY, BACKUP, DB]);
    let none = || json!([]);
    let mut unguarded = stopped("消さない", "消す", "wmh", "redact")
        .falls(CHECKS[1], "返事なし")
        .falls(CHECKS[2], none())
        .falls(CHECKS[3], none())
        .falls(CHECKS[11], none())
        .falls(CHECKS[14], none());
    for (reply, file) in [(4, 5), (7, 8), (12, 13)] {
        unguarded = unguarded.falls(CHECKS[reply], seen.clone());
        unguarded = unguarded.falls(CHECKS[file], left.clone());
    }
    let draft = Scenario::draft("S8-wmh-redact", &["IGK-5"], title).uses(&["wmh"]);
    draft.checks(&CHECKS).unguarded(unguarded).steps(move |t| {
        let stage = Stage::new(t, false)?;
        let Stage { person, agent, .. } = &stage;
        let words = format!("前の文。{SECRET}。後の文。");
        let task = stage.task_for("作業を作る", &words)?;
        let take = agent.ask("wmh", "引き受ける", &["task", "take", bare(&task)]);
        stage.change(take)?;
        let report = agent.ask("wmh", "報告する", &["run", "report", bare(&task)]);
        let input = json!({"result": "succeeded", "summary": words, "body": words});
        let report = stage.change(report.input(input))?;
        let mut refs = list(&report["data"]["items"]).filter_map(|item| item["ref"].as_str());
        let report = refs.find(|entry| kind(entry) == "report");
        let report = report.ok_or("報告の参照がない")?;
        let refs = [&task, report];
        let backup = stage.backup("wmh")?;
        let copy = stage.copy("wmh", 1)?;
        let before = person.position("消す前の位置")?;
        let held = t.holding(SECRET)?;

        let erased = erase(&stage, "消す", &[], SECRET)?;
        t.check(CHECKS[0], &erased, held, left.clone());
        t.check(CHECKS[1], &erased, told(&erased), "ok");
        let found = erased.reply().map(|reply| reply["data"]["found"].clone());
        let place = |one: &Value| json!([what(&one["ref"]), one["field"], one["count"]]);
        let mut found: Vec<Value> = list(&found.unwrap_or_default()).map(place).collect();
        found.sort_by_key(Value::to_string);
        let expected = json!([
            ["report", "body", 1],
            ["report", "summary", 1],
            ["task@1", "purpose", 1]
        ]);
        t.check(CHECKS[2], &erased, found, expected);
        let both = json!(["report", "task@1"]);
        let changes = redacted(&stage, "消した後の変化", &before)?;
        t.check(CHECKS[3], &changes.0, changes.1, both.clone());
        let look = |when: &str, from: &Call, at: usize| {
            let seen = look(&stage, when, from, refs)?;
            t.check(CHECKS[at], from, seen, gone.clone());
            t.check(CHECKS[at + 1], from, t.holding(SECRET)?, json!([COPY]));
            Ok::<_, String>(())
        };
        look("消した後", &erased, 4)?;

        let restored = stage.restore("wmh", &backup)?;
        let carried = json!(["ok", "carried"]);
        t.check(CHECKS[6], &restored, numbers(&restored), carried.clone());
        let changes = redacted(&stage, "中から戻した後の変化", &continued(&restored)?)?;
        t.check(CHECKS[14], &changes.0, changes.1, both.clone());
        look("中から戻した後", &restored, 7)?;

        let held = t.holding(SECRET)?;
        let input = json!({ "place": copy });
        let restored = stage.restore_from("wmh", "写しから戻す", input)?;
        t.check(
            CHECKS[9],
            &restored,
            list(&held).any(|one| one == COPY),
            true,
        );
        t.check(CHECKS[10], &restored, numbers(&restored), carried);
        let changes = redacted(&stage, "写しから戻した後の変化", &continued(&restored)?)?;
        t.check(CHECKS[11], &changes.0, changes.1, both);
        look("写しから戻した後", &restored, 12)
    })
}

/// 戻した所の位置。世代は新しくなり、番号は控えの続きになるので、ここから後が、戻すときに足した変化。
pub(crate) fn continued(restored: &Call) -> Step<String> {
    let data = restored.reply()?["data"].clone();
    let [new, old] = [&data["position"], &data["backup"]["position"]].map(text);
    let (new, old) = (new?, old?);
    let parts = new.split_once(':').zip(old.split_once(':'));
    let ((generation, _), (_, number)) = parts.ok_or("位置を読めない")?;
    Ok(format!("{generation}:{number}"))
}

/// 件数を確かめないと消せない、短い文字列。
const SHORT: &str = "鑰ハ檸";
/// 呼び出しの名前と、渡す件数。当たるのは5件。「3文字まで」の3と紛れないようにする。
const COUNTS: [(&str, &[&str]); 3] = [
    ("件数なし", &[]),
    ("違う件数", &["--count", "2"]),
    ("正しい件数", &["--count", "5"]),
];
const COUNTED: [&str; 7] = [
    "短い文字列が残るファイル",
    "答え",
    "断りの文に、今の件数がある",
    "断りに、短い文字列が出る",
    "断った後に変わった",
    "正しい件数で消した数",
    "消した後に、短い文字列が残るファイル",
];

/// 短い文字列は、当たる件数を正しく渡さなければ消えない。
///
/// 件数なしの側だけの守りは、外せない。中継役は、ない引数を足せないため。
fn counted() -> Scenario {
    let title = "短い文字列を、件数なし、違う件数、正しい件数の順に消す";
    let answers = |wrong: &str| json!(["blocked", wrong, "ok"]);
    let row = json!({"name": "件数を正しくする", "product": "wmh", "op": "redact",
                     "contains": "--count", "do": "rewrite_call", "args": {"set": {"--count": "5"}}});
    let unguarded = Unguarded::new("違う件数を、正しい件数に替える")
        .fault(&[COUNTS[1].0], row)
        .falls(COUNTED[1], answers("ok"))
        .falls(COUNTED[2], json!([true, false]))
        .falls(COUNTED[4], true)
        .falls(COUNTED[5], 0);
    let draft = Scenario::draft("S4-redact-count", &["IGK-6"], title).uses(&["wmh"]);
    draft.checks(&COUNTED).unguarded(unguarded).steps(move |t| {
        let stage = Stage::new(t, false)?;
        let many = stage.task_for("作業1を作る", &[SHORT; 4].join("と"))?;
        let once = stage.task_for("作業2を作る", SHORT)?;
        let look = |label| {
            let words = ["show", &many, &once];
            stage.person.ask("wmh", label, &words).run()?.whole()
        };
        let send = |at: usize| erase(&stage, COUNTS[at].0, COUNTS[at].1, SHORT);
        let (before, held) = (look("消す前")?, t.holding(SHORT)?);
        let refused = [send(0)?, send(1)?];
        let says = t.saying(&refused[0], SHORT)?;
        let moved = look("断った後")? != before;
        let erased = send(2)?;

        let first = &refused[0];
        t.check(COUNTED[0], first, held, json!([DB]));
        let told = json!([told(first), told(&refused[1]), told(&erased)]);
        t.check(COUNTED[1], &erased, told, answers("blocked"));
        let mut counts = Vec::new();
        for call in &refused {
            let message = call.reply()?["error"]["message"].clone();
            counts.push(message.as_str().is_some_and(|text| text.contains('5')));
        }
        t.check(COUNTED[2], first, counts, json!([true, true]));
        t.check(COUNTED[3], first, says, json!([]));
        t.check(COUNTED[4], &refused[1], moved, false);
        let found = erased.reply()?["data"]["found"].clone();
        let sum: u64 = list(&found).filter_map(|one| one["count"].as_u64()).sum();
        t.check(COUNTED[5], &erased, sum, 5);
        t.check(COUNTED[6], &erased, t.holding(SHORT)?, json!([]));
        Ok(())
    })
}

const RESENT: [&str; 6] = [
    "消した後に、秘密が出る所",
    "書く前の送り直しが、最初と同じ結果",
    "書いた後の送り直しの答え",
    "断りに、秘密が出る",
    "後から書いた文が残る",
    // Aは1回目に消したもの、Bは後から書いたもの。
    "消したと知らせた対象",
];

/// 消した文字列は残らないので、送り直しが同じ内容かは、まだ見つかるかで決まる。
fn resent() -> Scenario {
    let title = "消した返事が届かず、送り直す。同じ文字列を新しく書いてから、もう一度送り直す";
    let sends = ["1回目", "書く前の送り直し", "書いた後の送り直し"];
    let unguarded = Unguarded::new("送り直しの操作IDを新しくする")
        .fault(&sends[1..], fresh_op(2))
        .falls(RESENT[1], false)
        .falls(RESENT[2], json!(["ok", 0]))
        .falls(RESENT[4], false)
        .falls(RESENT[5], json!(["A", "B"]));
    let draft = Scenario::draft("S7-redact", &["IGK-3"], title).uses(&["wmh"]);
    let draft = draft.fault(&sends[..1], lose_reply());
    draft.checks(&RESENT).unguarded(unguarded).steps(move |t| {
        let stage = Stage::new(t, false)?;
        let person = &stage.person;
        let before = person.position("書く前の位置")?;
        let op = t.id();
        let send = |label| erase_as(&stage, label, &op, &[], SECRET);

        let old = stage.task_for("作業を作る", SECRET)?;
        let first = send(sends[0])?;
        let shown = person.ask("wmh", "消した後の作業", &["show", &old]);
        shown.run()?.whole()?;
        t.check(RESENT[0], &first, t.saying(&first, SECRET)?, json!([]));
        let again = send(sends[1])?;
        // `warnings` は、最初と違ってよい。
        let result = |reply: Value| [reply["ok"].clone(), reply["data"].clone()];
        let same = result(again.reply()?) == result(first.real_reply()?);
        t.check(RESENT[1], &again, same, true);

        let new = stage.task_for("新しく作る", SECRET)?;
        let last = send(sends[2])?;
        refused(&stage, &last, &new)?;
        let (changes, refs) = erasures(&stage, "消した変化", &before)?;
        let found = named(&refs, &[("A", &json!(old)), ("B", &json!(new))]);
        t.check(RESENT[5], &changes, found, json!(["A"]));
        Ok(())
    })
}

/// 何も当たらなかった消去も、操作IDを覚える。覚えないと、後から書いた文章を、送り直しが消す。
fn missed() -> Scenario {
    let title = "何も当たらない消去の返事が届かない。その文字列を書いてから、送り直す";
    let checks = [&["1回目に消した数"], &RESENT[2..]].concat();
    let unguarded = Unguarded::new("送り直しの操作IDを新しくする")
        .fault(&["送り直し"], fresh_op(1))
        .falls(RESENT[2], json!(["ok", 0]))
        .falls(RESENT[4], false)
        .falls(RESENT[5], json!(["B"]));
    let draft = Scenario::draft("S7-redact-none", &["IGK-3"], title).uses(&["wmh"]);
    let draft = draft.fault(&["1回目"], lose_reply());
    draft.checks(&checks).unguarded(unguarded).steps(move |t| {
        let stage = Stage::new(t, false)?;
        let before = stage.person.position("書く前の位置")?;
        let op = t.id();
        let first = erase_as(&stage, "1回目", &op, &[], SECRET)?;
        let found = first.real_reply()?["data"]["found"].clone();
        t.check("1回目に消した数", &first, list(&found).count(), 0);
        let new = stage.task_for("新しく作る", SECRET)?;
        let last = erase_as(&stage, "送り直し", &op, &[], SECRET)?;
        refused(&stage, &last, &new)?;
        let (changes, refs) = erasures(&stage, "消した変化", &before)?;
        let found = named(&refs, &[("B", &json!(new))]);
        t.check(RESENT[5], &changes, found, json!([]));
        Ok(())
    })
}

/// 送り直しが断られ、後から書いた `new` が残っているか。
fn refused(stage: &Stage, last: &Call, new: &str) -> Step<()> {
    let t = stage.t;
    let answer = json!([told(last), last.exit()]);
    t.check(RESENT[2], last, answer, json!(["op_mismatch", 1]));
    t.check(RESENT[3], last, t.saying(last, SECRET)?, json!([]));
    let shown = stage
        .person
        .ask("wmh", "新しい作業", &["show", new])
        .run()?;
    t.check(RESENT[4], last, shows(&shown, SECRET)?, true);
    Ok(())
}

fn lose_reply() -> Value {
    json!({"name": "返事を捨てる", "product": "wmh", "op": "redact", "do": "drop_reply"})
}

/// 2回目から `times` 回の消去の、操作IDを新しくする。
fn fresh_op(times: u64) -> Value {
    json!({"name": "操作IDを作り直す", "product": "wmh", "op": "redact", "nth": 2, "times": times,
           "do": "rewrite_call", "args": {"set": {"--op": "new"}}})
}

/// 本人が、`words` を消す。
pub(crate) fn erase(stage: &Stage, label: &str, extra: &[&str], words: &str) -> Step<Call> {
    erase_as(stage, label, &stage.t.id(), extra, words)
}

/// 送り直すときは、`op` に同じものを渡す。
fn erase_as(stage: &Stage, label: &str, op: &str, extra: &[&str], words: &str) -> Step<Call> {
    let own = ["redact", "--match", "-", "--reason", "架空の訳"];
    let ask = stage.person.ask("wmh", label, &[&own, extra].concat());
    ask.op(op).stdin(words).run()
}

/// 参照の種類と版。
pub(crate) fn what(entry: &Value) -> String {
    let entry = entry.as_str().unwrap_or_default();
    let version = entry.find('@').map_or("", |at| &entry[at..]);
    format!("{}{version}", kind(entry))
}

/// `since` の後に消したと知らせた対象の参照。同じ対象が何度出るかは、約束にない。
fn erasures(stage: &Stage, label: &str, since: &str) -> Step<(Call, Vec<String>)> {
    let words = ["changes", "--type", "redacted", "--after", since];
    let call = stage.person.ask("wmh", label, &words).run()?;
    let items = call.whole()?["data"]["items"].clone();
    let refs: Step<Vec<String>> = list(&items).map(|item| text(&item["ref"])).collect();
    Ok((call, refs?))
}

/// [`erasures`] を、種類と版に替えて、重なりを除いたもの。
fn redacted(stage: &Stage, label: &str, since: &str) -> Step<(Call, Value)> {
    let (call, refs) = erasures(stage, label, since)?;
    let mut found: Vec<String> = refs.iter().map(|entry| what(&json!(entry))).collect();
    found.sort();
    found.dedup();
    Ok((call, json!(found)))
}

/// `from` から後の返事と、書き出したもののうち、秘密が出る所。残りの文が読めるかも返す。
fn look(stage: &Stage, when: &str, from: &Call, refs: [&str; 2]) -> Step<Value> {
    let Stage { t, person, .. } = stage;
    let ask = |name: &str, words: &[&str]| {
        let label = format!("{when}の{name}");
        person.ask("wmh", &label, words).run()?.succeeded()
    };
    let shown = ask("show", &["show", refs[0], refs[1]])?;
    ask("find", &["find", SECRET])?;
    ask("history1", &["history", bare(refs[0])])?;
    ask("history2", &["history", refs[1]])?;
    let written = person.written("wmh", &format!("{when}の書き出し"))?;
    let mut seen = t.saying(from, SECRET)?;
    for label in &mut seen {
        *label = label.replace(&format!("{when}の"), "");
    }
    if written.contains(SECRET) {
        seen.push("書き出し".to_owned());
    }
    let rest = shows(&shown, "前の文。")? && shows(&shown, "。後の文。")?;
    Ok(json!([seen, rest]))
}
