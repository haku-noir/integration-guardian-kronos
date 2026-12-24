//! 控えから戻すシナリオ（S8、約束の5章）。
//!
//! 今の製品でできることに合わせ、文書の代わりに作業を直し、KBPの投入は、版を `refs` に挙げる。
//! **`basis` で値が引き継がれることは、見ていない。** KBPは、WMHの対象を `basis` に受けられない。

use serde_json::{Value, json};

use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::{Stage, made};
use crate::sends::answer;
use crate::trial::{Call, Step, Trial};
use crate::wmh::bare;

/// 控えの後に作る版と、戻した後に作る版の、目的の文。
const SECOND: &str = "架空の目的、控えの後";
const THIRD: &str = "架空の目的、戻した後";
const NONE: &str = "返事なし";

pub fn all() -> Vec<Scenario> {
    vec![version(), broken()]
}

fn stopped(about: &'static str, at: &'static str, product: &str, op: &str) -> Unguarded {
    let row = json!({"name": "止める", "product": product, "op": op, "do": "stop_before"});
    Unguarded::new(about).fault(&[at], row)
}

const VERSION: [&str; 9] = [
    "控えの後に作った版",
    "版2を挙げた投入",
    "戻した答え",
    "戻した直後の版2",
    "次の版",
    "KBPが持つ参照",
    "KBPが持つ参照を開いた答え",
    "KBPが持つ参照に、戻した後の文が出る",
    "次の版に、戻した後の文が出る",
];

/// 戻して失われた版の番号を、使い回さない。
fn version() -> Scenario {
    let title = "作業の版2をKBPが挙げた後、WMHを控えから戻して、もう一度直す";
    // KBPは、まだない版も `refs` に受け付ける。断るようになれば、このシナリオが知らせる。
    let unguarded = stopped("控えの後に、版2を作らない", "版2を作る", "wmh", "task edit")
        .falls(VERSION[0], NONE)
        .falls(VERSION[3], "not_found")
        .falls(VERSION[4], "版2以下")
        .falls(VERSION[6], "ok")
        .falls(VERSION[7], true);
    Scenario::draft("S8-wmh-version", &["IGK-1"], title)
        .uses(&["wmh", "kbp"])
        .checks(&VERSION)
        .unguarded(unguarded)
        .steps(|t| versions(t, false))
}

/// 今のDBが読めなくても、番号を使い回さない。
///
/// `numbers` が `skipped` になる訳がDBを壊したことなのは、壊すほかは同じ手順の `S8-wmh-version` が
/// `carried` になることで分かる。
fn broken() -> Scenario {
    let title = "S8-wmh-version と同じ流れで、戻す前に、WMHのDBを読めなくする";
    let checks = [&VERSION[..], &["壊した後のWMH"]].concat();
    let unguarded = stopped("控えから戻さない", "戻す", "wmh", "backup restore")
        .falls(VERSION[2], json!([NONE, null]))
        .falls(VERSION[3], "unavailable")
        .falls(VERSION[4], "unavailable")
        .falls(VERSION[6], "unavailable")
        .falls(VERSION[8], false);
    Scenario::draft("S8-wmh-broken", &["IGK-1"], title)
        .uses(&["wmh", "kbp"])
        .checks(&checks)
        .unguarded(unguarded)
        .steps(|t| versions(t, true))
}

fn versions(t: &Trial, broken: bool) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let Stage { person, agent, .. } = &stage;
    let add = person.ask("wmh", "作業を作る", &["task", "add"]);
    let task = json!({"title": "架空の作業", "purpose": "架空の目的", "scope": "架空の範囲",
                      "conditions": ["架空の条件"], "assignee": stage.lead, "ready": true});
    let task = text(&made(&stage.change(add.input(task))?))?;
    let (task, second) = (bare(&task), format!("{}@2", bare(&task)));
    let edit = |label, purpose| {
        let ask = person.ask("wmh", label, &["task", "edit", task]);
        ask.op(&t.id()).input(json!({ "purpose": purpose })).run()
    };
    let open = |label, entry: &str| person.ask("wmh", label, &["show", entry]).run();

    let backup = stage.backup("wmh")?;
    let made_second = edit("版2を作る", SECOND)?;
    t.check(VERSION[0], &made_second, told(&made_second), "ok");
    let capture = agent.ask("kbp", "投入", &["capture"]).op(&t.id());
    let captured = capture.input(json!({"body": "架空の気づき", "refs": [second]}));
    let captured = captured.run()?;
    t.check(VERSION[1], &captured, told(&captured), "ok");
    if broken {
        t.break_wmh()?;
        let after = open("壊した後", &second)?;
        t.check("壊した後のWMH", &after, told(&after), "unavailable");
    }

    let restored = stage.restore("wmh", &backup)?;
    let numbers = restored
        .reply()
        .map_or(Value::Null, |r| r["data"]["numbers"].clone());
    let expected = json!(["ok", if broken { "skipped" } else { "carried" }]);
    t.check(
        VERSION[2],
        &restored,
        json!([told(&restored), numbers]),
        expected,
    );
    let lost = open("戻した直後", &second)?;
    t.check(VERSION[3], &lost, status(&lost)?, "lost");

    let next = edit("もう一度直す", THIRD)?;
    // 約束は、前より大きいことだけを決めている。
    let version = next.reply()?["data"]["items"][0]["version"].as_u64();
    let larger = |v| {
        json!(if v > 2 {
            "版2より大きい"
        } else {
            "版2以下"
        })
    };
    let version = version.map_or(told(&next), larger);
    t.check(VERSION[4], &next, version, "版2より大きい");

    let entry = text(&made(&captured.reply()?))?;
    let entry = person
        .ask("kbp", "投入を読む", &["show", &entry])
        .run()?
        .whole()?;
    let held = &entry["data"]["items"][0]["detail"]["refs"];
    t.check(VERSION[5], &captured, held.clone(), json!([second]));
    let held = open("KBPが持つ参照を開く", &text(&held[0])?)?;
    t.check(VERSION[6], &held, status(&held)?, "lost");
    t.check(VERSION[7], &held, shows(&held, THIRD)?, false);
    let current = open("次の版を開く", task)?;
    t.check(VERSION[8], &current, shows(&current, THIRD)?, true);
    Ok(())
}

impl Stage<'_> {
    /// 控えを作り、その番号を返す。
    fn backup(&self, product: &'static str) -> Step<String> {
        let ask = self
            .person
            .ask(product, "控えを作る", &["backup", "create"]);
        text(&self.change(ask.input(json!({})))?["data"]["backup"]["id"])
    }

    fn restore(&self, product: &'static str, backup: &str) -> Step<Call> {
        let ask = self.person.ask(product, "戻す", &["backup", "restore"]);
        ask.op(&self.t.id())
            .input(json!({ "backup": backup }))
            .run()
    }
}

fn text(value: &Value) -> Step<String> {
    let found = value.as_str().map(str::to_owned);
    found.ok_or_else(|| format!("文字列でない: {value}"))
}

/// `ok` か、断りの記号。台本で止めたときは、返事がない。
fn told(call: &Call) -> Value {
    call.reply().map_or(json!(NONE), |reply| answer(&reply))
}

/// 開いた対象の状態。開けなければ、断りの記号。
fn status(call: &Call) -> Step<Value> {
    let reply = call.reply()?;
    let status = reply["data"]["items"][0]["status"].clone();
    Ok(if reply["ok"] == true {
        status
    } else {
        answer(&reply)
    })
}

/// 開いた返事のどこかに、`words` が出るか。
fn shows(call: &Call, words: &str) -> Step<bool> {
    Ok(call.reply()?.to_string().contains(words))
}
