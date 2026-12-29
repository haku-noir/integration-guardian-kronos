//! 欠けた組の候補は、その組を取った時点の履歴から選ぶ（IGK-1・8、ACZ-IO「控えの組」）。
use crate::actor::list;
use crate::acz_erasing::planted_with;
use crate::acz_linked::{indexing_acz, knowledge, timed};
use crate::acz_restore::outcome;
use crate::acz_set_restored::copies;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::proposing;
use crate::trial::{Call, Step, Trial};
use serde_json::{Value, json};

const CHECKS: [&str; 5] = [
    "戻した後に取った組では退避も捨てた期間の控えも選ばず、Bを使う",
    "承知の後、甲だけが戻り、乙と丙は検索にも出ない",
    "捨てた期間の組を指定すると、その時点に近いCを使う",
    "期間内の組では乙も戻り、丙は戻らない",
    "単体復元で世代の違う控えを選ぶとき、承知の前に捨てた内容が戻り得ると知らせる",
];
const GAP: &str = "<欠けた組>";
const SKIP: &str = "<期間内の控え>";
const ALONE: &str = "<単体復元>";

fn product(data: &Value) -> Value {
    list(&data["products"])
        .find(|p| p["product"] == "kbp")
        .cloned()
        .unwrap_or_default()
}

fn restore(stage: &Stage, label: &str, set: &Value, extra: &[&str]) -> Step<Call> {
    let t = stage.t;
    let id = set["id"].as_str().ok_or("組の番号がない")?;
    let words = [
        "backup",
        "restore",
        id,
        "--only",
        "kbp",
        "--as",
        &stage.admin,
    ];
    t.person("")
        .ask("acz", label, &[words.as_slice(), extra].concat())
        .op(&t.id())
        .run()
}

/// 承認前に三つの口を見る。警告が出る場所は限定しない。
fn examine(
    stage: &Stage,
    set: &Value,
    options: [&Value; 2],
    name: &str,
) -> Step<(Call, Value, bool)> {
    let t = stage.t;
    let id = set["id"].as_str().ok_or("組の番号がない")?;
    let verify = t
        .person("")
        .ask("acz", &format!("{name}を検査"), &["backup", "verify", id])
        .run()?
        .succeeded()?;
    let nearest = product(&verify.reply()?["data"])["nearest"].clone();
    let dry = restore(stage, &format!("{name}を試す"), set, &["--dry-run"])?.succeeded()?;
    let picked = product(&dry.reply()?["data"]);
    let n = t.relayed("kbp", "restore")?;
    let no = restore(stage, &format!("{name}を承知せず戻す"), set, &[])?;
    let mut warned = false;
    for call in [&verify, &dry, &no] {
        let reply = call.reply()?;
        for m in list(&reply["warnings"])
            .map(|w| &w["message"])
            .chain([&reply["error"]["message"]])
            .filter_map(Value::as_str)
        {
            t.learn(m);
            warned |= (m.contains("控えの後") || m.contains("復元後"))
                && (m.contains("捨て") || m.contains("破棄"))
                && (m.contains("戻る") || m.contains("復活") || m.contains("戻り"));
        }
    }
    let choice = options.map(|s| {
        let k = product(s);
        k["id"].is_string()
            && nearest["id"] == k["id"]
            && nearest["at"] == k["at"]
            && picked["backup"]["id"] == k["id"]
    });
    let safe = product(set)["missing"] == "busy"
        && picked["in_set"] == false
        && picked["accept_loss"] == true
        && outcome(&no)? == "blocked"
        && t.relayed("kbp", "restore")? == n;
    Ok((no, json!([safe, choice]), warned))
}

fn contents(stage: &Stage, set: &Value, label: &str, refs: &[String; 3]) -> Step<(Call, Value)> {
    restore(stage, label, set, &["--accept-loss"])?.succeeded()?;
    let [a, b, c] = refs;
    let asked = stage
        .person
        .ask("kbp", &format!("{label}の後の知識"), &["resolve", a, b, c])
        .run()?;
    let statuses: Vec<_> = list(&asked.whole()?["data"]["items"])
        .map(|i| i["status"].clone())
        .collect();
    let search = stage
        .person
        .ask(
            "kbp",
            &format!("{label}の後の検索"),
            &["search", "架空の知識", "--in", "knowledge"],
        )
        .run()?
        .succeeded()?;
    let hits = refs.each_ref().map(|r| search.text().contains(r));
    Ok((search, json!([statuses, hits])))
}

fn steps(t: &Trial) -> Step<()> {
    let (desk, _, first, stage, a) = planted_with(t, &[], |s, _| {
        knowledge(s, "甲", "架空の知識甲", "別", "normal")
    })?;
    desk.kill()?;
    let b = first.reply()?["data"]["backup"].clone();
    let make = |name: &str, mark: Option<&str>| -> Step<Value> {
        if let Some(m) = mark {
            t.mark(m, Some("--space"))?;
        }
        let words = ["backup", "create", "--as", &stage.admin];
        let call = t
            .person("")
            .ask("acz", name, &words)
            .op(&t.id())
            .run()?
            .succeeded()?;
        if let Some(m) = mark {
            t.mark(m, None)?;
        }
        Ok(call.reply()?["data"]["backup"].clone())
    };
    let second = knowledge(&stage, "乙", "架空の知識乙", "別", "normal")?;
    let c = make("Cを取る", Some(SKIP))?;
    let d = make("期間内の組D", Some(GAP))?;
    let third = knowledge(&stage, "丙", "架空の知識丙", "別", "normal")?;
    let f = make("戻す前の組F", None)?;
    let refs = [a, second, third];
    let before = copies(t, &stage.person, "Bへ戻す前")?[1];
    restore(&stage, "Bへ戻す", &b, &["--accept-loss"])?.unrefused()?;
    // Rの退避も残っていることを、選ぶ前に確かめる。
    let saved = copies(t, &stage.person, "Bへ戻した後")?[1] > before;
    let e = make("戻した後の組E", Some(GAP))?;
    let (call, value, _) = examine(&stage, &e, [&b, &f], "組E")?;
    t.check(
        CHECKS[0],
        &call,
        json!([saved, value]),
        json!([true, [true, [true, false]]]),
    );
    let (call, value, _) = examine(&stage, &d, [&c, &b], "組D")?;
    t.check(CHECKS[2], &call, value, json!([true, [true, false]]));
    let (call, value) = contents(&stage, &e, "組Eを戻す", &refs)?;
    t.check(CHECKS[1], &call, value, only_a());
    let (call, value) = contents(&stage, &d, "組Dを戻す", &refs)?;
    t.check(
        CHECKS[3],
        &call,
        value,
        json!([["ok", "ok", "not_found"], [true, true, false]]),
    );

    let h = make("単体復元前の組H", None)?;
    let i = make("単体復元用の組I", Some(GAP))?;
    let k = product(&b);
    let id = k["id"].as_str().ok_or("BにKBPがない")?;
    t.mark(ALONE, Some("--space"))?;
    stage
        .restore_from("kbp", "単体で戻す", json!({"backup":id}))?
        .unrefused()?;
    t.mark(ALONE, None)?;
    let pos = stage
        .person
        .ask("kbp", "今の世代", &["changes"])
        .run()?
        .whole()?;
    let generation = |p: &Value| {
        p["position"]
            .as_str()
            .and_then(|s| s.split_once(':'))
            .map(|(g, _)| g.to_owned())
            .ok_or("世代がない")
    };
    let different = generation(&pos["data"])? != generation(&product(&h))?;
    let (call, value, warned) = examine(&stage, &i, [&h, &b], "組I")?;
    t.check(
        CHECKS[4],
        &call,
        json!([value, different, warned]),
        json!([[true, [true, false]], true, true]),
    );
    copies(t, &stage.person, "最後")?;
    Ok(())
}
fn only_a() -> Value {
    json!([["ok", "not_found", "not_found"], [true, false, false]])
}

pub fn scenario() -> Scenario {
    let missing = |name: &str, mark: &str| json!({"name":name,"product":"kbp","op":"backup create","contains":mark,"times":"all","do":"refuse","code":"busy"});
    let skip =
        json!({"name":"Bへ戻さない","product":"acz","op":"backup restore","do":"stop_before"});
    let single = json!({"name":"単体で戻さない","product":"kbp","op":"backup restore","contains":ALONE,"do":"stop_before"});
    let off = Unguarded::new("Cも欠けさせ、Bへの戻しと単体復元を止める")
        // 製品がKBPを呼ぶ前に、進行役のCの呼び出しで比較の境を付ける。
        .fault(&["Cを取る"],json!({"name":"Cの前で区切る","product":"acz","op":"backup create","contains":SKIP,"do":"delay","when":"call","ms":1}))
        .fault(&[BY_PRODUCT], missing("Cを欠けさせる", SKIP))
        .fault(&["Bへ戻す"], skip)
        .fault(&["単体で戻す"], single)
        .falls(CHECKS[0], json!([false,[true, [false, true]]]))
        .falls(CHECKS[1], json!([["ok", "ok", "ok"], [true, true, true]]))
        .falls(CHECKS[2], json!([true, [false, true]]))
        .falls(CHECKS[3], only_a())
        .falls(CHECKS[4], json!([[true, [true, false]], false, false]));
    let mut draft = Scenario::draft(
        "S8-acz-set-earlier",
        &["IGK-1", "IGK-8"],
        "欠けた組を戻すときは選んだ時点の履歴に従い、単体復元で世代が違えば知らせる",
    );
    for label in ["知識甲の案", "知識乙の案", "知識丙の案"] {
        draft = draft.allow(proposing(label));
    }
    indexing_acz(timed(draft))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&CHECKS)
        .fault(&[BY_PRODUCT], missing("KBPを欠けさせる", GAP))
        .unguarded(off)
        .steps(steps)
}
