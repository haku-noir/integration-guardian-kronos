//! 利用者が会話を消しても、その会話を根拠にした知識と、発端にした投入は、厳しい値のままで、根拠が失われた
//! と分かること（IGK-5）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の「会話を消すとき」、`ACZ-IO.md` の `lost` と `changes`、KBPの
//! `docs/detail.md` の「ACZの会話」「変化の読み方」と見直しの印から書く。厳しくしてから、KBPが一度読み、
//! その後で消す。KBPが読む前に消す形は、約束の読み方が決まっていないので、見ていない。
//!
//! 守りを外すと、消さない。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::{deny, read, value};
use crate::acz_linked::{actor, link};
use crate::adoption::DRAFT;
use crate::desk::{Desk, Talk, fine};
use crate::kbp_reading::{delivering, item, patient, replied, run, status};
use crate::letters::{launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::proposing;
use crate::trial::{Call, Step, Trial};

const SECRET: &str = "柳鼠利休白茶";
const BEFORE: &str = "厳しくする前は、codexに投入と知識が出る";
const TIGHTENED: &str = "厳しくすると、codexに投入と知識が出ない";
const ASKED: &str = "消す前に、会話を根拠と発端にした記録と、抜粋が残るものが出る";
const RESOLVED: &str = "消した会話と、そのTurnは、lostになる";
const TOLD: &str = "changesに、消した会話が1件出る";
const MARKED: &str = "AIに返すと、根拠がmissingになり、source_lostが付く。抜粋は残る";
const KEPT: &str = "消した後も、codexに投入と知識が出ない";

/// 端末の `codex` が読む、投入と知識の様子。
fn codex(t: &Trial, stage: &Stage, at: &str, [entry, known]: [&str; 2]) -> Step<(Call, Value)> {
    let agent = t.agent("codex", &stage.lead)?;
    let ask = |what: &str, words: &[&str]| -> Step<Call> {
        let label = format!("{at}のcodexの{what}");
        agent.ask("kbp", &label, words).run()
    };
    let shown = ask("投入", &["show", entry])?;
    let opened = ask("知識", &["open", known, "--level", "4"])?;
    let seen = json!([status(&shown.reply()?), status(&opened.reply()?)]);
    Ok((opened, seen))
}

/// 消す前の確かめ。製品を調べ終えるまで読む。返すのは、`[対象の種類, 結び方, 抜粋が残るか]` も。
fn looked(desk: &Desk, talk: &Talk) -> Step<(Call, Value)> {
    let read = |now: &Value| {
        let mut products = list(&now["wrote"]).peekable();
        products.peek().is_some() && products.all(|one| one["state"] == "read")
    };
    let path = format!("{}/erase", talk.at);
    let call = desk.until("消す前に見る", &path, read)?;
    let found = call.reply()?;
    let records = list(&found["wrote"]).flat_map(|product| list(&product["items"]));
    let mut rows: Vec<Value> = records
        .map(|one| {
            let on = one["ref"].as_str().unwrap_or_default();
            let kind = on.split(['/', ':']).nth(1);
            let copied = one["excerpt_bytes"].as_u64().is_some_and(|n| n > 0);
            json!([kind, one["role"], copied])
        })
        .collect();
    rows.sort_by_key(Value::to_string);
    Ok((call, json!(rows)))
}

/// `claude` が知識を開いた様子。`[根拠の今, 抜粋が返ったか, 見直しの印]`。
fn marked(t: &Trial, stage: &Stage, known: &str) -> Step<(Call, Value)> {
    let claude = t.agent("claude", &stage.lead)?;
    let words = ["open", known, "--level", "4"];
    let call = claude.ask("kbp", "消した後のclaudeの知識", &words).run()?;
    let reply = call.reply()?;
    let parts = list(&reply["data"]["parts"]).flat_map(|part| list(&part["items"]));
    let now: Vec<&Value> = parts.map(|item| &item["now"]).collect();
    let mut marks: Vec<&Value> = list(&reply["data"]["heading"]["marks"]).collect();
    marks.sort_by_key(|mark| mark.to_string());
    let excerpt = reply.to_string().contains(SECRET);
    Ok((call, json!([now, excerpt, marks])))
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    patient(t, "")?;
    let capture = turn(&[run(&["kbp", "capture", "--input", "cap.json"])]);
    let a = desk.talk("会話", "claude", &launch(1, &[turn(&[]), capture]))?;
    actor(&desk, "Aの担当", &a)?;
    let body = json!({"body": "架空の投入"});
    t.plant("work/会話/cap.json", &body.to_string())?;
    for text in [
        "架空の一".to_owned(),
        format!("架空の二。合言葉は {SECRET}"),
    ] {
        fine(&desk.send(&text, &a, &t.id(), &text)?)?;
        desk.ended(&format!("{text}の応答の終わり"), &a)?;
    }
    let entry = item(&replied(t, "会話", "capture")?).0;
    // 利用者が、2番の応答を根拠にした案を書いて、採用する。
    let evidence = format!(
        "acz:thread/{}#turn=2 | 裏付け | 原文と照合 | 合言葉は {SECRET}",
        a.id()
    );
    let text = DRAFT.replace("evidence: []", &format!("evidence: [\"{evidence}\"]"));
    let made = stage.proposal("知識の案", &text)?;
    let known = stage.accepted("知識を採用する", &made)?;
    let written = [entry.as_str(), known.as_str()];
    let (call, seen) = codex(t, &stage, "前", written)?;
    t.check(BEFORE, &call, seen, json!(["ok", "ok"]));

    value(t, &desk, "Aを送れなくする", &a, deny())?;
    let (call, seen) = codex(t, &stage, "厳しくした後", written)?;
    let hidden = json!(["withheld", "withheld"]);
    t.check(TIGHTENED, &call, seen, hidden.clone());

    let changes = |label: &str, after: &[&str]| -> Step<(Call, Value)> {
        let words = [&["changes"], after].concat();
        let call = read(t, "index", label, &words)?;
        let data = call.reply()?["data"].clone();
        Ok((call, data))
    };
    let position = changes("消す前の位置", &[])?.1["position"].clone();
    let position = position.as_str().ok_or("changesの位置がない")?.to_owned();
    let (call, rows) = looked(&desk, &a)?;
    let expected = json!([
        ["entry", "source", false],
        ["knowledge", "support", true],
        ["proposal", "support", true],
    ]);
    t.check(ASKED, &call, rows, expected);
    let seen = call.reply()?["seen"].clone();
    let erase = json!({"seen": seen, "accept": []});
    let path = format!("{}/erase", a.at);
    let erased = desk.change("消す", &path, &t.id(), erase)?;
    // 守りを外すと呼ばないので、状態がない。
    if erased.exit().is_some() {
        fine(&erased)?;
    }

    let whole = format!("acz:thread/{}", a.id());
    let two = format!("{whole}#turn=2");
    let words = ["resolve", whole.as_str(), two.as_str()];
    let call = read(t, "index", "消した後のresolve", &words)?;
    let statuses: Vec<Value> = list(&call.reply()?["data"]["items"])
        .map(|item| item["status"].clone())
        .collect();
    t.check(RESOLVED, &call, json!(statuses), json!(["lost", "lost"]));
    let (call, data) = changes("消した後のchanges", &["--after", &position])?;
    let told: Vec<Value> = list(&data["items"])
        .map(|item| json!([item["ref"] == whole, item["type"], item["first_turn"]]))
        .collect();
    t.check(TOLD, &call, json!(told), json!([[true, "lost", null]]));
    let (call, seen) = marked(t, &stage, &known)?;
    let missing = json!([["missing"], true, ["scope", "source_lost"]]);
    t.check(MARKED, &call, seen, missing);
    let (call, seen) = codex(t, &stage, "消した後", written)?;
    t.check(KEPT, &call, seen, hidden);
    Ok(())
}

pub fn scenario() -> Scenario {
    let unguarded = Unguarded::new("会話を消さない")
        .fault(
            &["消す"],
            json!({"name": "消さない", "product": "desk", "do": "skip"}),
        )
        .falls(RESOLVED, json!(["ok", "ok"]))
        .falls(TOLD, json!([]))
        .falls(MARKED, json!([["same"], true, ["scope"]]));
    let title = "会話を消すと、根拠にした知識に印が付き、厳しくした値は緩まない";
    let draft = Scenario::draft("S5-kbp-erased", &["IGK-5"], title);
    delivering(draft)
        .allow(proposing("知識の案"))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&[BEFORE, TIGHTENED, ASKED, RESOLVED, TOLD, MARKED, KEPT])
        .unguarded(unguarded)
        .steps(steps)
}
