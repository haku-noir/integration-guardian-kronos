//! 控えから戻すシナリオ（S8、約束の5章）。
//!
//! 今の製品でできることに合わせ、文書の代わりに作業を直し、KBPの投入は、版を `refs` に挙げる。
//! **`basis` で値が引き継がれることは、見ていない。** KBPは、WMHの対象を `basis` に受けられない。

use serde_json::{Value, json};

use crate::actor::{Agent, Entries};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::{Stage, made};
use crate::sends::answer;
use crate::trial::{Call, Step, Trial};
use crate::wmh::bare;

/// 控えの後に作る版と、戻した後に作る版の、目的の文。
const SECOND: &str = "架空の目的、控えの後";
const THIRD: &str = "架空の目的、戻した後";
pub(crate) const NONE: &str = "返事なし";

pub fn all() -> Vec<Scenario> {
    vec![version(), broken(), actor(), kbp_only(), tighten()]
}

/// `at` の呼び出しを止めて、守りを外す。
pub(crate) fn stopped(about: &'static str, at: &'static str, product: &str, op: &str) -> Unguarded {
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
    let task = stage.task()?;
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
    let expected = json!(["ok", if broken { "skipped" } else { "carried" }]);
    t.check(VERSION[2], &restored, numbers(&restored), expected);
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

const ACTOR: [&str; 7] = [
    "1回目の投入の答え",
    "戻した答え",
    "戻した後の担当",
    "2回目の投入の答え",
    "登録し直した担当が、別のID",
    "残った投入",
    "1回目の投入の、担当と発端",
];

/// 戻して失われた担当は、変更できない。同じ名前で登録し直しても、別の担当になる。
fn actor() -> Scenario {
    let title = "控えの後に足した担当が投入し、WMHを控えから戻してから、もう一度投入する";
    let unguarded = stopped("控えから戻さない", "戻す", "wmh", "backup restore")
        .falls(ACTOR[1], json!([NONE, null]))
        .falls(ACTOR[2], "ok")
        .falls(ACTOR[3], "ok")
        .falls(ACTOR[5], json!(["1回目", "2回目"]));
    let draft = Scenario::draft("S8-wmh-actor", &["IGK-1"], title).uses(&["wmh", "kbp"]);
    draft.checks(&ACTOR).unguarded(unguarded).steps(|t| {
        let stage = Stage::new(t, true)?;
        let person = &stage.person;
        let add = |label| {
            let ask = person.ask("wmh", label, &["actor", "add"]);
            let ask = ask.input(json!({"name": "足した担当", "kind": "agent"}));
            text(&made(&stage.change(ask)?))
        };
        let backup = stage.backup("wmh")?;
        let actor = add("担当を足す")?;
        let agent = t.agent("claude", &actor)?;
        let first = stage.capture(&agent, "1回目")?;
        t.check(ACTOR[0], &first, told(&first), "ok");
        let restored = stage.restore("wmh", &backup)?;
        t.check(
            ACTOR[1],
            &restored,
            numbers(&restored),
            json!(["ok", "carried"]),
        );
        let gone = person
            .ask("wmh", "戻した後の担当", &["resolve", &actor])
            .run()?;
        t.check(ACTOR[2], &gone, status(&gone)?, "not_found");
        let second = stage.capture(&agent, "2回目")?;
        t.check(ACTOR[3], &second, told(&second), "not_found");
        let again = add("登録し直す")?;
        t.check(ACTOR[4], &gone, again != actor, true);

        let entries = person.entries("残った投入", &agent.source())?;
        t.check(ACTOR[5], &entries.links, bodies(&entries), json!(["1回目"]));
        let first = text(&made(&first.reply()?))?;
        let source = entries.saved.get(&first).map(|(_, source)| source);
        let shown = person
            .ask("kbp", "1回目の投入を読む", &["show", &first])
            .run()?;
        let by = &shown.whole()?["data"]["items"][0]["detail"]["created_by"];
        let expected = json!([actor, agent.source()]);
        t.check(ACTOR[6], &shown, json!([by, source]), expected);
        Ok(())
    })
}

const KBP_ONLY: [&str; 6] = [
    "投入の答え",
    "戻した答え",
    "戻した後の投入2",
    "投入3が、投入2と別のID",
    "残った投入",
    "WMHの位置が同じ",
];

/// KBPだけを戻す。失われた投入の参照は、後の投入を指さず、WMHの記録は変わらない。
fn kbp_only() -> Scenario {
    let title = "控えの後に投入し、KBPだけを控えから戻して、もう一度投入する";
    let unguarded = stopped("控えから戻さない", "戻す", "kbp", "backup restore")
        .falls(KBP_ONLY[1], json!([NONE, null]))
        .falls(KBP_ONLY[2], "ok")
        .falls(KBP_ONLY[4], json!(["投入1", "投入2", "投入3"]));
    let draft = Scenario::draft("S8-kbp-only", &["IGK-1"], title).uses(&["wmh", "kbp"]);
    draft.checks(&KBP_ONLY).unguarded(unguarded).steps(|t| {
        let stage = Stage::new(t, true)?;
        let Stage { person, agent, .. } = &stage;
        let first = stage.capture(agent, "投入1")?;
        let backup = stage.backup("kbp")?;
        let second = stage.capture(agent, "投入2")?;
        let before = person.position("戻す前の位置")?;
        let restored = stage.restore("kbp", &backup)?;
        t.check(
            KBP_ONLY[1],
            &restored,
            numbers(&restored),
            json!(["ok", "carried"]),
        );
        let same = person.position("戻した後の位置")? == before;
        t.check(KBP_ONLY[5], &restored, same, true);

        let lost = text(&made(&second.reply()?))?;
        let gone = person
            .ask("kbp", "戻した後の投入2", &["resolve", &lost])
            .run()?;
        t.check(KBP_ONLY[2], &gone, status(&gone)?, "not_found");
        let third = stage.capture(agent, "投入3")?;
        let answers = [&first, &second, &third].map(told);
        t.check(
            KBP_ONLY[0],
            &third,
            json!(answers),
            json!(["ok", "ok", "ok"]),
        );
        t.check(KBP_ONLY[3], &third, made(&third.reply()?) != lost, true);
        let entries = person.entries("残った投入", &agent.source())?;
        t.check(
            KBP_ONLY[4],
            &entries.links,
            bodies(&entries),
            json!(["投入1", "投入3"]),
        );
        Ok(())
    })
}

const TIGHTEN: [&str; 5] = [
    "厳しくした答え",
    "戻した答え",
    "当て直した数",
    "戻した後の公開範囲",
    "前の位置からの変化",
];

/// 控えの後に厳しくした公開範囲は、戻しても緩まない。
fn tighten() -> Scenario {
    let title = "控えの後に作業の公開範囲を厳しくし、WMHを控えから戻す";
    let ai = |except: Value| json!({"all": "allow", "except": except});
    let strict = ai(json!({"codex": "deny"}));
    let unguarded = stopped("公開範囲を厳しくしない", "厳しくする", "wmh", "visibility")
        .falls(TIGHTEN[0], NONE)
        .falls(TIGHTEN[2], 0)
        .falls(TIGHTEN[3], ai(json!({})));
    let draft = Scenario::draft("S8-wmh-tighten", &["IGK-5"], title).uses(&["wmh"]);
    draft.checks(&TIGHTEN).unguarded(unguarded).steps(move |t| {
        let stage = Stage::new(t, false)?;
        let person = &stage.person;
        let task = stage.task()?;
        let backup = stage.backup("wmh")?;
        let before = person.position("厳しくする前の位置")?;
        let ask = person.ask("wmh", "厳しくする", &["visibility", bare(&task)]);
        let set = ask.op(&t.id()).input(json!({ "ai": strict })).run()?;
        t.check(TIGHTEN[0], &set, told(&set), "ok");
        let restored = stage.restore("wmh", &backup)?;
        t.check(
            TIGHTEN[1],
            &restored,
            numbers(&restored),
            json!(["ok", "carried"]),
        );
        let again = restored.reply()?["data"]["reapplied"]["visibility"].clone();
        t.check(TIGHTEN[2], &restored, again, 1);
        let shown = person
            .ask("wmh", "戻した後の作業", &["resolve", &task])
            .run()?;
        let ai = shown.whole()?["data"]["items"][0]["ai"].clone();
        t.check(TIGHTEN[3], &shown, ai, strict.clone());
        let changes = person.ask("wmh", "前の位置から", &["changes", "--after", &before]);
        let changes = changes.run()?;
        t.check(TIGHTEN[4], &changes, told(&changes), "resync");
        Ok(())
    })
}

impl Stage<'_> {
    /// 版1の作業を作り、その参照を返す。
    pub(crate) fn task(&self) -> Step<String> {
        self.task_for("作業を作る", "架空の目的")
    }

    /// `purpose` を目的に書いた作業を作り、その参照を返す。
    pub(crate) fn task_for(&self, label: &str, purpose: &str) -> Step<String> {
        let add = self.person.ask("wmh", label, &["task", "add"]);
        let task = json!({"title": "架空の作業", "purpose": purpose, "scope": "架空の範囲",
                          "conditions": ["架空の条件"], "assignee": self.lead, "ready": true});
        text(&made(&self.change(add.input(task))?))
    }

    /// 呼び出しの名前と同じ本文で、投入する。
    fn capture(&self, agent: &Agent, name: &str) -> Step<Call> {
        let ask = agent.ask("kbp", name, &["capture"]).op(&self.t.id());
        ask.input(json!({ "body": name })).run()
    }

    /// 控えを作り、その番号を返す。
    pub(crate) fn backup(&self, product: &'static str) -> Step<String> {
        let ask = self.person.ask(
            product,
            &format!("{product}の控えを作る"),
            &["backup", "create"],
        );
        text(&self.change(ask.input(json!({})))?["data"]["backup"]["id"])
    }

    pub(crate) fn restore(&self, product: &'static str, backup: &str) -> Step<Call> {
        self.restore_from(product, "戻す", json!({ "backup": backup }))
    }

    pub(crate) fn restore_from(
        &self,
        product: &'static str,
        label: &str,
        input: Value,
    ) -> Step<Call> {
        let ask = self.person.ask(product, label, &["backup", "restore"]);
        ask.op(&self.t.id()).input(input).run()
    }
}

pub(crate) fn text(value: &Value) -> Step<String> {
    let found = value.as_str().map(str::to_owned);
    found.ok_or_else(|| format!("文字列でない: {value}"))
}

/// `ok` か、断りの記号。台本で止めたときは、返事がない。
pub(crate) fn told(call: &Call) -> Value {
    call.reply().map_or(json!(NONE), |reply| answer(&reply))
}

/// 戻した答えと、番号を引き継いだか。
pub(crate) fn numbers(restored: &Call) -> Value {
    let numbers = restored.reply().map(|r| r["data"]["numbers"].clone());
    json!([told(restored), numbers.unwrap_or_default()])
}

/// 残った投入の全部の本文。
pub(crate) fn bodies(entries: &Entries) -> Value {
    let mut bodies: Vec<_> = entries.saved.values().map(|(body, _)| body).collect();
    bodies.sort();
    json!(bodies)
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
pub(crate) fn shows(call: &Call, words: &str) -> Step<bool> {
    Ok(call.reply()?.to_string().contains(words))
}
