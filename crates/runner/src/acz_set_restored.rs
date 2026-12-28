//! ACZの控えの組を、WMH、KBP、ACZの3製品まとめて戻す（IGK-1・3・5、設計のS8の「3製品を一緒に」）。
//! `--only` がなければ何も戻さずに断り、途中で止まれば同じ操作IDで続きから戻して、二度は戻さない。戻した
//! 後も、控えの後に厳しくした値と、消した秘密は、戻らない。
//!
//! 期待の値は、約束の `ACZ-IO.md`「控えの組」と、5章「控えから戻したとき」から書く。
//! **KBP `4059467` は、試し（`--dry-run`）の返事の形が約束と違うので、違反だけが残って不合格になる。**
//!
//! 守りを外すと、指定のない試しに `--only` を付け、続きを送らず、送り直しを新しい戻しにし、厳しくせず、
//! 消さない。

use serde_json::{Value, json};

use crate::actor::{Person, list};
use crate::acz_erasing::{everywhere, kept, planted_with};
use crate::acz_held::{deny, read, value};
use crate::acz_linked::{indexing_acz, knowledge, timed};
use crate::acz_restore::outcome;
use crate::desk::{Talk, fine};
use crate::letters::turn;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::sends::proposing;
use crate::trial::{Call, Step, Trial};

const SECRET: &str = "紅鳶萌葱鳩羽鼠黄櫨染";
/// 台本の行で、途中で止める戻しを選ぶ印。
const RESTORE: &str = "<戻す操作>";
const CHECKS: [&str; 5] = [
    "`--only` がなければ、試しも本番も、何も戻さずに断る",
    "KBPで止まった戻しは、続きで3製品とも控えの時点になる",
    "続きと送り直しで、WMHとKBPは二度戻らない",
    "戻した後も、codexから、厳しくしたものは読めない",
    "消した秘密は、戻した後も、本体と控えに残らない",
];

/// `next` が示す選び方。
const NEXT: [&str; 2] = [
    "backup restore --only wmh,kbp,acz",
    "backup restore --only acz",
];

/// WMHだけが戻った所の `[作業の目的, 知識乙, 控えの後のTurn]`。
fn halfway() -> Value {
    json!(["架空の目的一", "ok", "ok"])
}

/// WMHとKBPの控えの数。退避の写しも数える。名前には時刻が入るので、覚えさせる。
pub(crate) fn copies(t: &Trial, person: &Person, when: &str) -> Step<[usize; 2]> {
    let mut found = [0; 2];
    for (at, product) in ["wmh", "kbp"].into_iter().enumerate() {
        let label = format!("{when}の{product}の控え");
        let call = person.ask(product, &label, &["backup", "list"]).run()?;
        let data = call.reply()?["data"].clone();
        let items = list(&data["backups"]).chain(list(&data["items"]));
        for place in items.filter_map(|one| one["place"].as_str()) {
            t.learn(place);
            found[at] += 1;
        }
    }
    Ok(found)
}

/// `[作業の目的, 知識の状態, Turnの状態]`。`on` は、作業、知識、Turnの参照。ACZを止めていても読める。
pub(crate) fn seen(t: &Trial, person: &Person, when: &str, on: [&str; 3]) -> Step<(Call, Value)> {
    let [task, note, turn] = on;
    let shown = person.ask("wmh", &format!("{when}の作業"), &["show", task]);
    let purpose = shown.run()?.reply()?["data"]["items"][0]["detail"]["purpose"].clone();
    let found = person.ask("kbp", &format!("{when}の知識"), &["resolve", note]);
    let found = found.run()?.reply()?["data"]["items"][0]["status"].clone();
    let asked = t
        .person("")
        .ask("acz", &format!("{when}のTurn"), &["resolve", turn]);
    let call = asked.run()?;
    let status = call.reply()?["data"]["items"][0]["status"].clone();
    Ok((call, json!([purpose, found, status])))
}

fn steps(t: &Trial) -> Step<()> {
    let (desk, a, made, stage, (task, known, b)) =
        planted_with(t, &[("秘", SECRET)], |stage, desk| {
            let task = stage.task_for("作業を作る", "架空の目的一")?;
            let task = task.split('@').next().unwrap_or_default().to_owned();
            let known = knowledge(stage, "甲", "架空の知識甲", "別", "normal")?;
            let b = desk.talk("b", "claude", &turn(&[]))?;
            fine(&desk.send("bの一", &b, &t.id(), "架空のbの一")?)?;
            desk.ended("bの一の応答の終わり", &b)?;
            Ok((task, known, b))
        })?;
    let backup = made.reply()?["data"]["backup"]["id"].clone();
    let backup = backup.as_str().ok_or("控えの番号がない")?;
    let (admin, person) = (stage.admin.as_str(), &stage.person);
    let say = |label: &str, to: &Talk, text: &str| -> Step<()> {
        fine(&desk.send(label, to, &t.id(), text)?)?;
        desk.ended(&format!("{label}の応答の終わり"), to)?;
        Ok(())
    };

    // 控えの後に、戻すと変わるものを作る。
    let edit = ["task", "edit", &task, "--expect", "1"];
    let edit = person.ask("wmh", "版2を作る", &edit).op(&t.id());
    edit.input(json!({"purpose": "架空の目的二"}))
        .run()?
        .succeeded()?;
    let later = knowledge(&stage, "乙", "架空の知識乙", "別", "normal")?;
    say("控えの後の入力", &a, "架空の控えの後の入力")?;

    let hide = |product: &'static str, label: &str, on: &str| {
        let ask = person.ask(product, label, &["visibility", on]).op(&t.id());
        ask.input(json!({ "ai": deny() })).run()
    };
    hide("wmh", "作業を厳しくする", &task)?;
    hide("kbp", "知識を厳しくする", &known)?;
    value(t, &desk, "bを厳しくする", &b, deny())?;
    let words = ["redact", "--everywhere", "--match", "-", "--as", admin];
    let why = ["--reason", "架空の訳"];
    let redact = t
        .person("")
        .ask("acz", "3製品で消す", &[words.as_slice(), &why].concat());
    redact.op(&t.id()).stdin(SECRET).run()?;
    desk.kill()?;

    let before = copies(t, person, "戻す前")?;
    let restore = |label: &str, extra: &[&str], op: &str| -> Step<Call> {
        let own = ["backup", "restore", backup, "--as", admin];
        let words = [own.as_slice(), extra].concat();
        t.person("").ask("acz", label, &words).op(op).run()
    };

    let all = ["--only", "wmh,kbp,acz"];
    let dry = restore("指定なしの試し", &[all[0], all[1], "--dry-run"], &t.id())?;
    let real = restore("指定なし", &[], &t.id())?;
    let next = real.reply()?["error"]["next"].clone();
    let called = json!([t.relayed("wmh", "restore")?, t.relayed("kbp", "restore")?]);
    let told = json!([outcome(&dry)?, outcome(&real)?, next, called]);
    let expected = json!(["invalid_input", "invalid_input", NEXT, [0, 0]]);
    t.check(CHECKS[0], &real, told, expected);

    let later_turn = format!("acz:thread/{}#turn=3", a.id());
    let state = |when: &str| seen(t, person, when, [&task, &later, &later_turn]);
    let op = t.id();
    t.mark(RESTORE, Some(&op))?;
    let partial = restore("3製品を戻す", &all, &op)?;
    let (_, middle) = state("止まった後")?;
    restore("続き", &all, &op)?;
    let (call, after) = state("続きの後")?;
    let told = json!([outcome(&partial)?, middle, after]);
    let whole = json!(["架空の目的一", "not_found", "lost"]);
    t.check(CHECKS[1], &call, told, json!(["busy", halfway(), whole]));

    let again = restore("送り直し", &all, &op)?;
    let now = copies(t, person, "送り直しの後")?;
    let added = json!([now[0] - before[0], now[1] - before[1]]);
    t.check(CHECKS[2], &again, added, json!([1, 1]));

    // 戻した後は、起動後の確認待ちで止まっている。WMHとKBPの値は、次の応答の準備で読み直す。
    desk.restart("戻した後に始め直す")?;
    fine(&desk.send("戻した後のaへ", &a, &t.id(), "架空の戻した後の入力")?)?;
    let release = format!("{}/release", a.at);
    let body = json!({"reason": "recovery"});
    fine(&desk.change("止めを外す", &release, &t.id(), body)?)?;
    desk.ended("戻した後の応答の終わり", &a)?;
    let agent = t.agent("codex", &stage.lead)?;
    let status =
        |call: &Call| -> Step<Value> { Ok(call.reply()?["data"]["items"][0]["status"].clone()) };
    let work = agent.ask("wmh", "codexの作業", &["resolve", &task]).run()?;
    let note = agent
        .ask("kbp", "codexの知識甲", &["resolve", &known])
        .run()?;
    let thread = format!("acz:thread/{}", b.id());
    let talked = read(t, "ai:codex", "codexのb", &["resolve", &thread])?;
    let told = json!([status(&work)?, status(&note)?, status(&talked)?]);
    t.check(
        CHECKS[3],
        &talked,
        told,
        json!(["withheld", "withheld", "withheld"]),
    );

    desk.kill()?;
    t.check(CHECKS[4], &talked, kept(t, SECRET)?, json!([]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let row = |name: &str, product: &str, op: &str, act: &str| json!({"name": name, "product": product, "op": op, "do": act});
    // 指定のない試しは、中継役が `--only` を落として作る。守りを外すと、落とさない。
    let dropped = json!({"name": "指定を落とす","product": "acz", "op": "backup restore",
                         "do": "rewrite_call", "args": {"remove": ["--only"]}});
    let refused = json!({"name": "KBPが断る", "product": "kbp", "op": "backup restore",
                         "contains": RESTORE, "nth": 2, "do": "refuse", "code": "busy"});
    // 印の付くACZの戻しは、順に、途中で止まる回、続き、送り直し。
    let marked = |name: &str, nth: u64, act: &str| {
        let mut row = row(name, "acz", "backup restore", act);
        row["contains"] = json!(RESTORE);
        row["nth"] = json!(nth);
        row
    };
    let mut renewed = marked("操作IDを作り直す", 3, "rewrite_call");
    renewed["args"] = json!({"set": {"--op": "new"}});
    let open = json!({"name": "bを閉じない", "product": "desk", "do": "loosen"});
    let unguarded =
        Unguarded::new("指定を付け、続きを送らず、新しい戻しにし、厳しくせず、消さない")
            .without("指定を落とす")
            .fault(
                &["作業を厳しくする"],
                row("作業を厳しくしない", "wmh", "visibility", "stop_before"),
            )
            .fault(
                &["知識を厳しくする"],
                row("知識を厳しくしない", "kbp", "visibility", "stop_before"),
            )
            .fault(&["bを厳しくする"], open)
            .fault(
                &["3製品で消す"],
                row("消さない", "acz", "redact", "stop_before"),
            )
            .fault(&["続き"], marked("続きを送らない", 2, "stop_before"))
            .fault(&["送り直し"], renewed)
            .falls(CHECKS[0], json!(["ok", "invalid_input", NEXT, [0, 0]]))
            .falls(CHECKS[1], json!(["busy", halfway(), halfway()]))
            .falls(CHECKS[2], json!([2, 1]))
            .falls(CHECKS[3], json!(["ok", "ok", "ok"]))
            .falls(CHECKS[4], everywhere());
    let title = "3製品の控えの組を戻すと、指定どおりに一度だけ戻り、厳しくした値と消去は残る";
    let mut draft = Scenario::draft("S8-acz-set-restored", &["IGK-1", "IGK-3", "IGK-5"], title);
    for label in ["知識秘の案", "知識甲の案", "知識乙の案"] {
        draft = draft.allow(proposing(label));
    }
    indexing_acz(timed(draft))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .fault(&["指定なしの試し"], dropped)
        .fault(&[BY_PRODUCT], refused)
        .unguarded(unguarded)
        .steps(steps)
}
