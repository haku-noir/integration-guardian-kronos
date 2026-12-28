//! 会話を `codex` に送れなくして、KBPが読む前に消しても、写した文が `codex` に出ないこと（IGK-5）。
//!
//! 期待の値は、`ACZ-IO.md` の2章「利用者が削除したThreadでは」と例 `resolve.erased`、約束の4章「後から
//! `deny` に変わったとき」から書く。`lost` には削除した時の値が `index` と人の読みに付き、AIには付かない。
//! KBPは、前に確かめた値より緩い値が返っても緩めない。そのために、一度 `agy` を不可にしてKBPに読ませ、
//! `codex` だけの不可に替えてから、すぐ消す。
//! ACZが消す前の一覧などでKBPを呼ぶと、KBPがその場で変化を読み、読むかどうかが時刻で変わる。「読む前に
//! 消す」を毎回起こすため、厳しくする前から消し終えるまで、KBPからACZを隠す。
//!
//! 守りを外すと、`codex` だけの不可に替えない。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::{deny, read, value};
use crate::acz_linked::{actor, link};
use crate::adoption::DRAFT;
use crate::desk::{Talk, fine};
use crate::kbp_reading::{delivering, hide_acz, item, patient, replied, run, show_acz, status};
use crate::letters::{launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::proposing;
use crate::trial::{Call, Step, Trial};

const SECRET: &str = "柳鼠利休白茶";
const BEFORE: &str = "消す前は、claudeに出て、agyには出ない";
const RESOLVED: &str = "消した会話のlostは、indexと人に削除した時の値が付き、AIには付かない";
const CODEX: &str =
    "消した後、codexに投入、抜粋、値を尋ねていないTurnの投入、後で書いた投入が出ない";
const AGY: &str = "覚えていた厳しい値は、lostの緩い値で緩まない";
const CLAUDE: &str = "claudeには、全部出る";

/// `provider` が読む、対象ごとの様子。知識は、根拠の段まで開く。
fn seen(t: &Trial, stage: &Stage, at: &str, provider: &str, on: &[&str]) -> Step<(Call, Value)> {
    let agent = t.agent(provider, &stage.lead)?;
    let mut last = None;
    let mut told = Vec::new();
    for (n, one) in on.iter().enumerate() {
        let words = match one.starts_with("kbp:knowledge/") {
            true => vec!["open", one, "--level", "4"],
            false => vec!["show", one],
        };
        let label = format!("{at}の{provider}の{n}");
        let call = agent.ask("kbp", &label, &words).run()?;
        told.push(status(&call.reply()?));
        last = Some(call);
    }
    Ok((last.ok_or("対象がない")?, json!(told)))
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    patient(t, "")?;
    let write = |file: &str| turn(&[run(&["kbp", "capture", "--input", file])]);
    let script = [write("first.json"), write("second.json"), turn(&[])];
    let a: Talk = desk.talk("会話", "claude", &launch(1, &script))?;
    actor(&desk, "Aの担当", &a)?;
    let plant = |name: &str, body: &str| {
        let body = json!({ "body": body }).to_string();
        t.plant(&format!("work/会話/{name}"), &body)
    };
    plant("first.json", "架空の投入の一")?;
    plant("second.json", "架空の投入の二")?;
    let say = |text: &str| -> Step<()> {
        fine(&desk.send(text, &a, &t.id(), text)?)?;
        desk.ended(&format!("{text}の応答の終わり"), &a)?;
        Ok(())
    };
    say(&format!("架空の一。合言葉は {SECRET}"))?;
    let first = item(&replied(t, "会話", "first.json")?).0;
    let evidence = format!(
        "acz:thread/{}#turn=1 | 裏付け | 原文と照合 | 合言葉は {SECRET}",
        a.id()
    );
    let text = DRAFT.replace("evidence: []", &format!("evidence: [\"{evidence}\"]"));
    let made = stage.proposal("知識の案", &text)?;
    let known = stage.accepted("知識を採用する", &made)?;

    // KBPに、agyの不可を覚えさせる。
    let agy = json!({"all": "allow", "except": {"agy": "deny"}});
    value(t, &desk, "agyに送れなくする", &a, agy)?;
    let on = [first.as_str(), known.as_str()];
    let (_, by_claude) = seen(t, &stage, "消す前", "claude", &on)?;
    let (call, by_agy) = seen(t, &stage, "消す前", "agy", &on)?;
    let expected = json!([["ok", "ok"], ["withheld", "withheld"]]);
    t.check(BEFORE, &call, json!([by_claude, by_agy]), expected);
    // ここから消すまで、AIは `kbp` を読まない。2番と3番のTurnの値は、KBPが一度も尋ねない。
    say("架空の二")?;
    say("架空の三")?;
    let second = item(&replied(t, "会話", "second.json")?).0;
    let usual = hide_acz(t)?;
    let narrowed = desk.value("codexだけに送れなくする", &a, &t.id(), &deny())?;
    // 守りを外すと呼ばないので、状態がない。
    if narrowed.exit().is_some() {
        fine(&narrowed)?;
    }
    let path = format!("{}/erase", a.at);
    let found = desk.until("消す前に見る", &path, |now| {
        let mut products = list(&now["wrote"]).peekable();
        products.peek().is_some() && products.all(|one| one["state"] == "read")
    })?;
    let erase = json!({"seen": found.reply()?["seen"], "accept": []});
    fine(&desk.change("消す", &path, &t.id(), erase)?)?;

    show_acz(t, &usual)?;

    // 削除の後に、まだだれも挙げていないTurnを発端にして、エージェントが書く。
    let third = format!("acz:thread/{}#turn=3", a.id());
    let writer = t.agent("claude", &stage.lead)?;
    let words = ["capture", "--source", third.as_str()];
    let ask = writer.ask("kbp", "消した後の投入", &words).op(&t.id());
    let ask = ask.input(json!({"body": "架空の投入の三"}));
    let late = item(&ask.run()?.succeeded()?.reply()?).0;

    let on = [first.as_str(), &known, &second, &late];
    let (call, by_codex) = seen(t, &stage, "消した後", "codex", &on)?;
    let hidden = json!(vec!["withheld"; 4]);
    t.check(CODEX, &call, by_codex, hidden);
    let (call, by_agy) = seen(t, &stage, "消した後", "agy", &on[..3])?;
    t.check(AGY, &call, by_agy, json!(vec!["withheld"; 3]));
    let (call, by_claude) = seen(t, &stage, "消した後", "claude", &on)?;
    t.check(CLAUDE, &call, by_claude, json!(vec!["ok"; 4]));

    let turns = [1, 2].map(|n| format!("acz:thread/{}#turn={n}", a.id()));
    let words = ["resolve", turns[0].as_str(), turns[1].as_str()];
    let mut told = Vec::new();
    let mut last = None;
    for (who, reader) in [("索引", "index"), ("人", "human"), ("AI", "ai:claude")] {
        let call = read(t, reader, &format!("消した後の{who}のresolve"), &words)?;
        // 2番には、ACZが当てはまる知識を渡すことがあり、その値も合わさる。渡すかは混み具合で変わるので、
        // `codex` の値だけを見る。
        let reply = call.reply()?;
        let mut items = list(&reply["data"]["items"]);
        let mut rows: Vec<Value> = Vec::new();
        if let Some(one) = items.next() {
            rows.push(json!([one["status"], one["ai"], one["external"]]));
        }
        rows.extend(items.map(|one| {
            let codex = &one["ai"]["except"]["codex"];
            json!([one["status"], codex, one["external"]])
        }));
        told.push(rows);
        last = Some(call);
    }
    let last = last.ok_or("読み手がない")?;
    let kept = json!([["lost", deny(), "none"], ["lost", "deny", "none"]]);
    let bare = vec![json!(["lost", null, null]); 2];
    t.check(RESOLVED, &last, json!(told), json!([kept, kept, bare]));
    Ok(())
}

pub fn scenario() -> Scenario {
    let agy = json!({"all": "allow", "except": {"agy": "deny"}});
    let remained = json!([["lost", agy, "none"], ["lost", null, "none"]]);
    let bare = vec![json!(["lost", null, null]); 2];
    let unguarded = Unguarded::new("codexだけの不可に替えない")
        .fault(
            &["codexだけに送れなくする"],
            json!({"name": "替えない", "product": "desk", "do": "skip"}),
        )
        .falls(CODEX, json!(vec!["ok"; 4]))
        .falls(RESOLVED, json!([remained, remained, bare]));
    let title = "会話を送れなくしてすぐ消しても、写した文は送れない相手に出ない";
    let draft = Scenario::draft("S5-kbp-hasty", &["IGK-5"], title);
    delivering(draft)
        .allow(proposing("知識の案"))
        .uses(&["wmh", "kbp", "acz"])
        .checks(&[BEFORE, CODEX, AGY, CLAUDE, RESOLVED])
        .unguarded(unguarded)
        .steps(steps)
}
