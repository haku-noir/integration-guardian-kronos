//! WMHにつないでいないACZの控えと書き出し（IGK-8、`ACZ-IO.md` の2章「控え、復元、書き出し」）。利用者の
//! 担当がまだないので、`--as` を省ける。つなぐと担当が決まり、つなぎを解いても省けない。どちらでも、
//! エージェントの環境（`ACZ_TOKEN` と `ACZ_FOR=ai:…`）からは断られる。
//!
//! エージェントと人の呼び出しは引数が同じなので、守りを外す台本の行は、何回目の呼び出しかで選ぶ。

use std::path::Path;

use serde_json::{Value, json};

use crate::acz_linked;
use crate::desk::{Desk, fine};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::trial::{Call, Step, Trial};

const UNLINKED: &str = "つなぐ前の、--as のない控えと書き出し";
const AGENT: &str = "エージェントの環境からの控えと書き出し";
const OMITTED: &str = "担当が決まった後の、--as のない控えと書き出し";
const NAMED: &str = "担当を書いた控えと書き出し";

const LINK: &str = "WMHをつなぐ";
const UNLINK: &str = "WMHのつなぎを解く";

/// 控えと書き出し。人なら `--as` に `actor` を書き、なければ省く。返すのは、控え、書き出しの順。
fn both(t: &Trial, who: &str, actor: Option<&str>, agent: bool) -> Step<[Call; 2]> {
    let out = t.place.work().join(format!("書き出し-{who}"));
    let out = out.to_string_lossy();
    let extra: Vec<&str> = actor.into_iter().flat_map(|one| ["--as", one]).collect();
    let run = |what: &str, words: &[&str]| {
        let words = [words, &extra].concat();
        let ask = t.person("").ask("acz", &format!("{who}の{what}"), &words);
        // エージェントの呼び出しには `--op` を付けない。ACZは、断るときに `op:` の行を出さないため。
        match agent {
            true => ask
                .env("ACZ_FOR", Path::new("ai:claude"))
                .env("ACZ_TOKEN", Path::new("fictional-token"))
                .run(),
            false => ask.op(&t.id()).run(),
        }
    };
    let made = run("控え", &["backup", "create"])?;
    let exported = run("書き出し", &["export", "--to", &out])?;
    // 中にIDと時刻があるので、照合値は毎回変わる。
    if let Some(sum) = exported.reply()?["data"]["sha256"].as_str() {
        t.learn(sum);
    }
    Ok([made, exported])
}

/// 成功なら `ok`、断られたら、その記号。
fn outcome(call: &Call) -> Step<Value> {
    let reply = call.reply()?;
    Ok(match reply["ok"] == true {
        true => json!("ok"),
        false => reply["error"]["code"].clone(),
    })
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, false)?;
    let desk = Desk::open(t)?;
    let [made, exported] = both(t, "つなぐ前の人", None, false)?;
    let by = made.reply()?["data"]["backup"]["by"].clone();
    let told = json!([outcome(&made)?, by, outcome(&exported)?]);
    t.check(UNLINKED, &made, told, json!(["ok", null, "ok"]));
    let before = both(t, "つなぐ前のエージェント", None, true)?;

    let body = json!({"user_actor": stage.admin});
    let link = desk.change(LINK, "/api/v1/products/wmh/link", &t.id(), body)?;
    // 守りを外すと呼ばないので、状態がない。
    if link.exit().is_some() {
        fine(&link)?;
    }

    let omitted = both(t, "つないだ後の人", None, false)?;
    let [made, exported] = both(t, "担当を書いた人", Some(&stage.admin), false)?;
    let by = made.reply()?["data"]["backup"]["by"].clone();
    let told = json!([outcome(&made)?, by, outcome(&exported)?]);
    t.check(NAMED, &made, told, json!(["ok", stage.admin, "ok"]));
    let after = both(t, "つないだ後のエージェント", None, true)?;
    let refused: Step<Vec<Value>> = before.iter().chain(&after).map(outcome).collect();
    t.check(
        AGENT,
        &after[0],
        json!(refused?),
        json!(vec!["needs_person"; 4]),
    );

    let unlink = desk.change(UNLINK, "/api/v1/products/wmh/unlink", &t.id(), json!({}))?;
    if link.exit().is_some() {
        fine(&unlink)?;
    }
    let last = t
        .person("")
        .ask("acz", "解いた後の控え", &["backup", "create"]);
    let last = last.op(&t.id()).run()?;
    let told: Step<Vec<Value>> = omitted.iter().chain([&last]).map(outcome).collect();
    t.check(
        OMITTED,
        &last,
        json!(told?),
        json!(vec!["invalid_input"; 3]),
    );
    Ok(())
}

pub fn all() -> Vec<Scenario> {
    // 人とエージェントを合わせた順で、エージェントの呼び出しは2回目と5回目。
    let mut unguarded = Unguarded::new("エージェントを人にして、WMHをつながない").fault(
        &[LINK],
        json!({"name": "つながない", "product": "desk", "do": "skip"}),
    );
    for (name, op, label) in [
        ("控え", "backup create", "の控え"),
        ("書き出し", "export", "の書き出し"),
    ] {
        for (nth, who) in [
            (2, "つなぐ前のエージェント"),
            (5, "つないだ後のエージェント"),
        ] {
            let at = [&*format!("{who}{label}").leak()];
            let row = json!({"name": format!("{who}の{name}を人にする"), "product": "acz", "op": op,
                "nth": nth, "do": "rewrite_call",
                "env": {"set": {"ACZ_FOR": "human"}, "remove": ["ACZ_TOKEN"]}});
            unguarded = unguarded.fault(&at, row);
        }
    }
    let unguarded = unguarded
        .falls(AGENT, json!(vec!["ok"; 4]))
        .falls(OMITTED, json!(vec!["ok"; 3]));
    let title = "WMHにつないでいないACZは `--as` なしで控えと書き出しができ、つないだ後は断る";
    let draft = Scenario::draft("S8-acz-unlinked", &["IGK-8"], title);
    let draft = acz_linked::timed(draft.uses(&["wmh", "acz"]));
    let draft = draft.checks(&[UNLINKED, AGENT, OMITTED, NAMED]);
    vec![draft.unguarded(unguarded).steps(steps)]
}
