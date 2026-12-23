//! 人とエージェントが渡すものと、呼び出しの順番。

#![cfg(windows)]

mod common;

use std::fs;

use common::*;
use runner::order::orders;
use runner::place::Place;
use runner::plan::{Fault, Plan, Unguarded};
use runner::settings::Settings;
use runner::trial::{Step, Trial};
use runner::ulid;
use runner::verdict::Seen;
use serde_json::{Value, json};

const PERSON: &str = "wmh:actor/01QAP30VM0M9AH7HZ0YVNAG2HK";
const LEAD: &str = "wmh:actor/01QAP36BD0GTZ9MNBP5MRPMC16";

fn play(
    settings: &Settings,
    name: &str,
    order: &[usize],
    faults: &[Value],
    steps: &dyn Fn(&Trial) -> Step<()>,
) -> Seen {
    let mut plan = Plan {
        id: "S10-x",
        rules: vec!["IGK-3"],
        title: "",
        uses: vec!["kbp"],
        faults: Vec::new(),
        checks: Vec::new(),
        unguarded: Unguarded::new(""),
        allows: Vec::new(),
        varies: Vec::new(),
    };
    let labels = ["一つ目", "二つ目"];
    for (row, label) in faults.iter().zip(labels) {
        plan.faults.push(Fault {
            at: vec![label],
            row: row.clone(),
        });
    }
    let faults: Vec<&Value> = faults.iter().collect();
    let place = Place::create(settings, name, &["kbp"], &faults).unwrap();
    Trial::new(settings, &place, order).play(&plan, true, steps)
}

#[test]
fn people_and_agents_are_named_as_the_contract_says() {
    let folder = Folder::new("named");
    let settings = folder.settings(&[("kbp", json!({}))], "");
    let seen = play(&settings, "one", &[], &[], &|t| {
        let (person, agent) = (t.person(PERSON), t.agent("claude", LEAD)?);
        let input = json!({"body": "架空の気づき"});
        let add = agent.ask("kbp", "投入", &["capture"]).op(&ulid::new());
        add.input(input.clone()).run()?.succeeded()?;

        // 次のTurnでは、読んだものの値が会話に残り、発端が進む。
        let first = agent.source();
        let turn = fs::read_dir(t.place.dir.join("turn")).unwrap();
        let files: Vec<_> = turn.map(|entry| entry.unwrap().path()).collect();
        let values = files
            .iter()
            .find(|p| p.to_string_lossy().ends_with(".ai.jsonl"));
        let values = values.unwrap();
        let read =
            json!({"ref": "kbp:entry/x", "ai": {"all": "allow", "except": {"codex": "deny"}}});
        let before = fs::read_to_string(values).unwrap();
        fs::write(values, format!("{before}{read}\n")).unwrap();
        agent.next_turn()?;
        let after = fs::read_to_string(values).unwrap();
        assert_eq!(after, format!("{}\n", json!({"ai": read["ai"]})));

        let add = agent.ask("kbp", "次の投入", &["capture"]).op(&ulid::new());
        add.input(input).run()?.succeeded()?;
        for (label, source) in [("前", first), ("今", agent.source())] {
            let found = person.ask("kbp", label, &["links", &source]).run()?;
            let items = &found.reply()?["data"]["results"][0]["items"];
            t.check(label, &found, items.as_array().map(Vec::len), 1);
        }
        Ok(())
    });
    assert_eq!(seen.checks.len(), 2, "{:?}", seen.problems);
    assert!(
        seen.checks.iter().all(|c| c.observed == 1),
        "{:?}",
        seen.checks
    );

    let calls = &seen.trace["calls"];
    let names = |call: &Value| -> Vec<String> {
        let env = call["env"].as_object().unwrap().keys();
        let fixed = |name: &&String| name.ends_with("_DATA") || name.ends_with("_CONFIG");
        env.filter(|name| !fixed(name)).cloned().collect()
    };
    // エージェントは環境変数、人は引数。人を環境変数で渡さない。
    let agent = &calls[0];
    assert_eq!(
        names(agent),
        [
            "ACZ_AI",
            "ACZ_FOR",
            "KBP_ACTOR",
            "KBP_AI",
            "KBP_FOR",
            "KBP_SOURCE",
            "KBP_SPACE",
            "WMH_ACTOR",
            "WMH_AI",
            "WMH_FOR",
            "WMH_SOURCE",
            "WMH_SPACE"
        ]
    );
    assert_eq!(agent["env"]["KBP_FOR"], "ai:claude");
    assert!(!agent["args"].to_string().contains("--as"));
    let person = &calls[2];
    assert_eq!(names(person), ["ACZ_FOR", "KBP_FOR", "WMH_FOR"]);
    assert_eq!(person["env"]["KBP_FOR"], "human");
    assert!(person["args"].to_string().contains("--as"));
    // 6つの場所と設定は、どの呼び出しにも渡る。
    assert_eq!(person["env"].as_object().unwrap().len(), 9);
}

/// 同じ操作IDの投入が重なっても、どの順番でも1件になる。
#[test]
fn every_order_of_two_calls_can_be_played() {
    let folder = Folder::new("orders");
    let settings = folder.settings(&[("kbp", json!({}))], "");
    let gate = |name: &str, label: &str| json!({"name": name, "product": "kbp", "contains": label, "do": "gate", "when": "reply"});
    let gates = [gate("待つA", "一つ目"), gate("待つB", "二つ目")];
    let mut ends = Vec::new();
    for (index, order) in orders(&[2, 2]).iter().enumerate() {
        let seen = play(&settings, &index.to_string(), order, &gates, &|t| {
            let agent = t.agent("claude", LEAD)?;
            let op = ulid::new();
            let ask = |label| {
                let ask = agent.ask("kbp", label, &["capture"]).op(&op);
                ask.input(json!({"body": "架空の気づき"}))
            };
            let calls = vec![(ask("一つ目"), "待つA"), (ask("二つ目"), "待つB")];
            let calls = t.interleave(calls)?;
            let same = calls[0].reply()? == calls[1].reply()?;
            t.check("同じ返事", &calls[0], same, true);
            let first = calls[0].ended_at < calls[1].ended_at;
            t.check("一つ目が先に返る", &calls[0], first, true);
            Ok(())
        });
        assert!(seen.problems.is_empty(), "{order:?}: {:?}", seen.problems);
        assert_eq!(seen.checks[0].observed, true, "{order:?}");
        ends.push((order.clone(), seen.checks[1].observed.clone()));
    }
    for (order, first) in ends {
        // 後に出てくる方が、後に返る。
        assert_eq!(first, order[3] == 1, "{order:?}");
    }
    // 段が足りない順番では、進めない。
    let short = play(&settings, "short", &[0], &gates, &|t| {
        let agent = t.agent("claude", LEAD)?;
        let ask = agent.ask("kbp", "一つ目", &["capture"]).op(&ulid::new());
        let ask = ask.input(json!({"body": "架空"}));
        t.interleave(vec![(ask, "待つA")]).map(drop)
    });
    assert!(
        short.problems[0].contains("段が足りず"),
        "{:?}",
        short.problems
    );
}
