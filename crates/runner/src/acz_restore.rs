//! ACZを控えから戻すこと（IGK-1・5・8、約束の5章「控えから戻したとき」、`ACZ-IO.md` の2章「控え、復元、
//! 書き出し」）。控えの後に、会話を増やし、1つを `codex` に送れなくし、秘密を消してから戻す。WMHには
//! つながないので、`--as` は省く。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::{deny, read, value};
use crate::desk::{Desk, Talk, fine};
use crate::fake;
use crate::letters::turn;
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::trial::{Call, Step, Trial};

const SECRET: &str = "鶸萌黄鴇浅葱鈍銀";
/// 台本の行で、戻す呼び出しと送り直しを選ぶ印。
const RESTORE: &str = "<戻す操作>";

const BUSY: &str = "サーバーが動いている間の、試しと戻し";
const DOWN: &str = "サーバーを止めている間のresolve";
const LOST: &str = "試したときと戻したときの、失われる会話とTurn";
const GONE: &str = "失われたTurnと会話を開いた答え";
const CLOSED: &str = "戻した後の、codexに送れなくした会話";
const ERASED: &str = "戻した後の、消した文が出るか";
const RESYNC: &str = "戻す前の位置から読んだ changes";
const NUMBER: &str = "戻した後のTurnの番号が、戻す前より大きい";
const AGAIN: &str = "同じ操作IDで送り直した戻し";

/// 成功なら `ok`、断られたら、その記号。
pub fn outcome(call: &Call) -> Step<Value> {
    let reply = call.reply()?;
    Ok(match reply["ok"] == true {
        true => json!("ok"),
        false => reply["error"]["code"].clone(),
    })
}

fn steps(t: &Trial) -> Step<()> {
    let desk = Desk::open(t)?;
    desk.overlapping();
    // 戻した後は、同じフォルダで新しく起動するので、何回目の起動かを限らない。
    let script: Vec<Value> = std::iter::repeat_n(turn(&[]), 4).flatten().collect();
    let talk = |folder: &str| desk.talk(folder, "claude", &script);
    let say = |label: &str, to: &Talk, text: &str| -> Step<()> {
        fine(&desk.send(label, to, &t.id(), text)?)?;
        desk.ended(&format!("{label}の応答の終わり"), to)?;
        Ok(())
    };
    let ask = |label: &str, words: &[&str]| t.person("").ask("acz", label, words);
    let change = |label: &str, words: &[&str], op: &str| ask(label, words).op(op).run();

    let (a, b) = (talk("a")?, talk("b")?);
    say("aの一", &a, &format!("架空の一。合言葉は {SECRET}"))?;
    say("bの一", &b, "架空の二")?;
    let made = change("控えを作る", &["backup", "create"], &t.id())?.succeeded()?;
    let id = made.reply()?["data"]["backup"]["id"].clone();
    let id = id.as_str().ok_or("控えの番号がない")?;
    say("aの二", &a, "架空の三。控えの後")?;
    let c = talk("c")?;
    say("cの一", &c, "架空の四。控えの後の会話")?;
    value(t, &desk, "bを閉じる", &b, deny())?;
    let redact = ask("消す", &["redact", "--match", "-"]);
    redact.op(&t.id()).stdin(SECRET).run()?;
    let before = ask("戻す前の位置", &["changes"]).run()?.succeeded()?;
    let before = before.reply()?["data"]["position"].clone();
    let before = before.as_str().ok_or("位置がない")?;

    let real = ["backup", "restore", id, "--only", "acz"];
    let tried = ["backup", "restore", id, "--only", "acz", "--dry-run"];
    let dry = change("動いている間の試し", &tried, &t.id())?;
    let wet = change("動いている間の戻し", &real, &t.id())?;
    let told = json!([outcome(&dry)?, outcome(&wet)?]);
    t.check(BUSY, &wet, told, json!(["busy", "busy"]));
    desk.kill()?;
    let thread = |talk: &Talk| format!("acz:thread/{}", talk.id());
    let numbered = |talk: &Talk, n: u32| format!("{}#turn={n}", thread(talk));
    let call = ask("止めた間のresolve", &["resolve", &numbered(&a, 1)]).run()?;
    let item = call.reply()?["data"]["items"][0].clone();
    let told = json!([item["status"], item["state"]]);
    t.check(DOWN, &call, told, json!(["ok", "completed"]));

    let dry = change("戻しを試す", &tried, &t.id())?.succeeded()?;
    let op = t.id();
    t.mark(RESTORE, Some(&op))?;
    let first = change("戻す", &real, &op)?.succeeded()?;
    let lost = |call: &Call| -> Step<Value> {
        let data = call.reply()?["data"].clone();
        Ok(json!([data["lost_threads"], data["lost_turns"]]))
    };
    let range = json!([{"thread": thread(&a), "first": 2, "last": 2}]);
    let expected = json!([[thread(&c)], range]);
    let told = json!([lost(&dry)?, lost(&first)?]);
    t.check(LOST, &first, told, json!([expected, expected]));
    desk.restart("始め直す")?;

    let words = ["resolve", &numbered(&a, 2), &thread(&c)];
    let call = ask("失われた分を開く", &words).run()?;
    let items = call.reply()?["data"]["items"].clone();
    let told = json!([
        items[0]["status"],
        items[0]["title"],
        items[0]["ai"],
        items[1]["status"]
    ]);
    t.check(GONE, &call, told, json!(["lost", null, null, "not_found"]));
    let closed = thread(&b);
    let status = |reader: &str, label: &str| -> Step<(Call, Value)> {
        let call = read(t, reader, label, &["resolve", &closed])?;
        let status = call.reply()?["data"]["items"][0]["status"].clone();
        Ok((call, status))
    };
    let (_, claude) = status("ai:claude", "claudeから見たb")?;
    let (call, codex) = status("ai:codex", "codexから見たb")?;
    let reapplied = first.reply()?["data"]["reapplied"]["visibility"].as_u64();
    let told = json!([codex, claude, reapplied > Some(0)]);
    t.check(CLOSED, &call, told, json!(["withheld", "ok", true]));
    let shown = ask("aの一を開く", &["resolve", &numbered(&a, 1)]).run()?;
    let shown = shown.reply()?.to_string().contains(SECRET);
    let words = ["changes", "--after", before];
    let old = ask("戻す前の位置から", &words).run()?;
    t.check(RESYNC, &old, outcome(&old)?, "resync");

    // 戻した後は、起動後の確認待ちで止まっている。
    let next = "架空の五。戻した後";
    let sent = desk.send("戻した後のaへ", &a, &t.id(), next)?;
    let made = fine(&sent)?["items"][0]["ref"].clone();
    let release = format!("{}/release", a.at);
    let body = json!({"reason": "recovery"});
    fine(&desk.change("止めを外す", &release, &t.id(), body)?)?;
    desk.ended("戻した後の応答の終わり", &a)?;
    let number = made.as_str().and_then(|made| made.rsplit_once("#turn="));
    let number: Option<u32> = number.and_then(|(_, n)| n.parse().ok());
    t.check(NUMBER, &sent, number > Some(2), true);
    let inputs = fake::by_provider(t.place, &a.folder)?;
    let mut handed = list(&inputs["claude"]).filter_map(Value::as_str);
    let handed = handed.find(|input| input.contains(next));
    let handed = handed.ok_or("戻した後の入力が届いていない")?;
    let told = json!([shown, handed.contains(SECRET)]);
    t.check(ERASED, &sent, told, json!([false, false]));

    desk.kill()?;
    let again = change("送り直し", &real, &op)?;
    let same = again.reply()?["data"] == first.reply()?["data"];
    let call = ask("送り直した後に開く", &["resolve", &numbered(&a, 3)]).run()?;
    let kept = call.reply()?["data"]["items"][0]["status"].clone();
    t.check(AGAIN, &again, json!([same, kept]), json!([true, "ok"]));
    Ok(())
}

pub fn all() -> Vec<Scenario> {
    let checks = [
        BUSY, DOWN, LOST, GONE, CLOSED, ERASED, RESYNC, NUMBER, AGAIN,
    ];
    let unguarded = Unguarded::new("閉じず、消さず、送り直しを新しい戻しにする")
        .fault(
            &["bを閉じる"],
            json!({"name": "閉じない", "product": "desk", "do": "loosen"}),
        )
        .fault(
            &["消す"],
            json!({"name": "消さない", "product": "acz", "op": "redact", "do": "stop_before"}),
        )
        .fault(
            &["送り直し"],
            json!({"name": "操作IDを作り直す", "product": "acz", "contains": RESTORE, "nth": 2,
                   "do": "rewrite_call", "args": {"set": {"--op": "new"}}}),
        )
        .falls(CLOSED, json!(["ok", "ok", false]))
        .falls(ERASED, json!([true, true]))
        .falls(AGAIN, json!([false, "lost"]));
    let title = "ACZを控えから戻しても、厳しくした値と消去は効き、番号は別の内容を指さない";
    let draft = Scenario::draft("S8-acz", &["IGK-1", "IGK-5", "IGK-8"], title);
    let draft = draft.uses(&["acz"]).checks(&checks);
    vec![draft.unguarded(unguarded).steps(steps)]
}
