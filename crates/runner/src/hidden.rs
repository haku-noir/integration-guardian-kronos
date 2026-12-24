//! エージェントが伏せた、影響の大きい知識を、元に戻すか（S5、約束の3章、`KBP-IO.md` の2章）。
//!
//! 守りを外すと、エージェントの代理の却下が、本人の却下に替わる。問いが消え、利用者は元に戻せない。

use std::path::Path;

use serde_json::{Value, json};

use crate::actor::list;
use crate::adoption::DRAFT;
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{answer, proposing};
use crate::trial::{Call, Step};
use crate::visibility::denies;

/// 台本の印。
const PERSON: &str = "<本人>";
const CHECKS: [&str; 4] = [
    "操作ごとの結果",
    "番に出た問い",
    "問いごとの判断の記録",
    "送り直しの返事が、最初と同じ",
];

#[derive(Clone, Copy)]
enum Act {
    /// エージェントが、知識をこのプロバイダに送れなくする。
    Hide(&'static [&'static str]),
    /// エージェントが、`proposal` のこの操作を行う。代理で記録するか。
    Agent(&'static str, bool),
    Person(&'static str),
    /// 前と同じ操作IDで送り直す。
    Again(&'static str),
}
use Act::{Again, Agent, Hide, Person};

/// 守りを外すと、本人の操作に替わる呼び出し。
const REPLACED: &str = "却下する（代理）";

/// 呼び出しの名前、操作、守りありと、守りを外したときの結果。結果は、答え、利用者の番にある問いの数、
/// 知識の送れないプロバイダ。
#[rustfmt::skip]
const ROWS: [(&str, Act, &str, &str); 12] = [
    ("伏せる", Hide(&["codex"]), "ok | 1 | codex", "ok | 1 | codex"),
    ("採用する", Agent("accept", false), "needs_person | 1 | codex", "needs_person | 1 | codex"),
    ("採用する（代理）", Agent("accept", true), "needs_person | 1 | codex", "needs_person | 1 | codex"),
    ("差し戻す", Agent("return", false), "needs_person | 1 | codex", "needs_person | 1 | codex"),
    ("差し戻す（代理）", Agent("return", true), "needs_person | 1 | codex", "needs_person | 1 | codex"),
    ("却下する", Agent("reject", false), "needs_person | 1 | codex", "needs_person | 1 | codex"),
    // 直せる人がいないので、本人も差し戻せない。
    ("本人が差し戻す", Person("return"), "blocked | 1 | codex", "blocked | 1 | codex"),
    (REPLACED, Agent("reject", true), "needs_person | 1 | codex", "ok | 0 | codex"),
    ("本人が採用する", Person("accept"), "ok | 0 | -", "conflict | 0 | codex"),
    ("採用を送り直す", Again("accept"), "ok | 0 | -", "conflict | 0 | codex"),
    ("もう一度伏せる", Hide(&["agy", "codex"]), "ok | 1 | agy+codex", "ok | 1 | agy+codex"),
    ("本人が却下する", Person("reject"), "ok | 0 | agy+codex", "ok | 0 | agy+codex"),
];

pub fn all() -> Vec<Scenario> {
    let title = "影響の大きい知識をエージェントが伏せ、元に戻すかを利用者が決める";
    let row = json!({"name": "代理を本人に替える", "product": "kbp", "op": "proposal reject",
                     "contains": "--decided-by", "do": "rewrite_call",
                     "env": {"set": {"KBP_FOR": "human"}},
                     "args": {"set": {"--as": PERSON}, "remove": ["--decided-by", "--source"]}});
    let lost: Value = ROWS
        .into_iter()
        .map(|(name, _, _, lost)| (name, json!(lost)))
        .collect();
    let unguarded = Unguarded::new("エージェントの代理の却下を、本人の却下に替える")
        .fault(&[REPLACED], row)
        .falls(CHECKS[0], lost)
        .falls(CHECKS[2], json!([["rejected"], ["rejected"]]));
    let draft = Scenario::draft("S5-hidden", &["IGK-6", "IGK-7"], title).uses(&["wmh", "kbp"]);
    let draft = draft.allow(proposing("知識を出す")).checks(&CHECKS);
    vec![draft.unguarded(unguarded).steps(|t| {
        let stage = Stage::new(t, true)?;
        t.mark(PERSON, Some(&stage.admin))?;
        let made = DRAFT.replace("impact: normal", "impact: high");
        let on = stage.accepted("知識の採用", &stage.proposal("知識を出す", &made)?)?;
        let (mut table, mut asked, mut op) = (json!({}), Vec::<Value>::new(), t.id());
        let (mut before, mut same) = (Value::Null, None);
        for (name, act, ..) in ROWS {
            if !matches!(act, Again(_)) {
                op = t.id();
            }
            let call = perform(&stage, name, act, &on, asked.last(), &op)?;
            let reply = call.reply()?;
            let label = format!("{name}の後の番");
            let inbox = stage.person.ask("kbp", &label, &["inbox"]).run()?;
            let inbox = inbox.whole()?["data"]["items"].clone();
            if let (Hide(_), [one]) = (act, &list(&inbox).collect::<Vec<_>>()[..]) {
                asked.push((*one).clone());
            }
            let ask = stage
                .person
                .ask("kbp", &format!("{name}の後の知識"), &["resolve", &on]);
            let denied = denies(&ask.run()?.whole()?["data"]["items"][0]["ai"]);
            let (told, count) = (answer(&reply), list(&inbox).count());
            let told = told.as_str().unwrap_or("読めない");
            table[name] = json!(format!("{told} | {count} | {denied}"));
            if matches!(act, Again(_)) {
                same = Some((call, reply == before));
            }
            before = reply;
        }
        let (call, same) = same.ok_or("送り直しがない")?;
        let kept: Value = ROWS
            .into_iter()
            .map(|(name, _, kept, _)| (name, json!(kept)))
            .collect();
        t.check(CHECKS[0], &call, table, kept);
        let target = format!("{on}@1");
        let content = |one: &Value| json!([one["kind"], one["why"], one["target"] == *target]);
        let question = json!(["proposal", "hidden_high_impact", true]);
        let found: Vec<Value> = asked.iter().map(content).collect();
        t.check(CHECKS[1], &call, found, json!([question, question]));
        let mut decided = Vec::new();
        for (at, one) in asked.iter().enumerate() {
            let words = ["proposal", "show", one["ref"].as_str().unwrap_or_default()];
            let ask = stage
                .person
                .ask("kbp", &format!("問い{}の記録", at + 1), &words);
            let made = ask.run()?.whole()?["data"]["decisions"].clone();
            // 本人が、代理でなく決めたものだけを、結果の名前にする。
            let own = |one: &Value| {
                let by = [&one["decided_by"], &one["recorded_by"]];
                let own = by.iter().all(|by| **by == *stage.admin) && one["proxy"].is_null();
                [one, &one["result"]][usize::from(own)].clone()
            };
            decided.push(list(&made).map(own).collect::<Vec<_>>());
        }
        t.check(
            CHECKS[2],
            &call,
            json!(decided),
            json!([["accepted"], ["rejected"]]),
        );
        t.check(CHECKS[3], &call, same, true);
        Ok(())
    })]
}

fn perform(
    stage: &Stage,
    name: &str,
    act: Act,
    on: &str,
    question: Option<&Value>,
    op: &str,
) -> Step<Call> {
    let (verb, by_agent, by_proxy) = match act {
        Hide(all) => {
            let except: Value = all.iter().map(|one| (*one, json!("deny"))).collect();
            let input = json!({"ai": {"all": "allow", "except": except}, "reason": "架空の訳"});
            let ask = stage.agent.ask("kbp", name, &["visibility", on]);
            return ask.op(op).input(input).run();
        }
        Agent(verb, by_proxy) => (verb, true, by_proxy),
        Person(verb) | Again(verb) => (verb, false, false),
    };
    let question = question.ok_or("番に、問いがちょうど1つ出ていない")?;
    let (target, rev) = (question["ref"].as_str(), question["rev"].to_string());
    let target = target.ok_or("問いの参照がない")?;
    let source = format!("acz:thread/{}#turn=7", stage.t.id());
    let mut words = vec!["proposal", verb, target, "--expect", &rev];
    if by_proxy {
        words.extend(["--decided-by", &stage.admin, "--source", &source]);
    }
    let input = match verb {
        "accept" => json!({}),
        _ => json!({"reason": "架空の訳"}),
    };
    // 守りを外すときに替えられるように、エージェントの名乗りも引数で渡す。
    let agent = stage.t.person(&stage.lead);
    let who = if by_agent { &agent } else { &stage.person };
    let mut ask = who.ask("kbp", name, &words);
    if by_agent {
        ask = ask.env("KBP_FOR", Path::new("ai:claude"));
    }
    ask.op(op).input(input).run()
}
