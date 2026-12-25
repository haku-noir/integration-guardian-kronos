//! 送れない対象に触れて断られるとき、返事から何が分かるか（S4、IGK-4、約束の4章）。
//!
//! 見るのは、呼ぶ側が渡していない、送れない対象の参照、題、件数。守りを外すと、読む相手が、送れる
//! プロバイダに替わる。

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::actor::Agent;
use crate::adoption::{DRAFT, revised};
use crate::plan::Unguarded;
use crate::restore::text;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{answer, first, proposing, sourcing};
use crate::trial::Step;
use crate::wmh::bare;

/// 送れない対象の題に入れる語。
const SEALED: &str = "封印";
const CHECK: &str = "操作ごとの、答えと漏れたもの";

/// 呼び出しの名前、操作、入力、守りありと、守りを外したときの結果。結果は、答えと、漏れたもの。
/// 答えが約束から読み取れなければ、`-` と書いて比べない。記号だけが読み取れなければ、`断る` と書く。
/// `$H` などは、対象の参照に替える。
type Row = [&'static str; 5];

/// Hは作業、Cは動いている子、Rはその実行で、どれも送れない。VはHを、HはWを待つ。Pは、Cの親。
#[rustfmt::skip]
const WMH: &[Row] = &[
    ["引き受ける", "task take $H", "{}", "withheld |", "withheld |"],
    ["実行を始める", "run start $H", "{}", "withheld |", "withheld |"],
    ["報告する", "run report $H", r#"{"result": "failed", "summary": "要点", "body": "本文"}"#,
     "withheld |", "withheld |"],
    ["緩める", "visibility $H", r#"{"ai": {"all": "allow", "except": {}}}"#,
     "withheld |", "needs_person |"],
    ["依存を足す", "task depend $W", r#"{"on": "$H", "kind": "done"}"#, "withheld |", "withheld |"],
    ["結ぶ", "link add $W", r#"{"to": "$H", "role": "related"}"#, "withheld |", "withheld |"],
    // ここから、断る訳になった対象を、呼ぶ側は渡していない。
    ["待つ作業を始める", "run start $V", "{}", "blocked |", "blocked | H"],
    ["巡る依存を足す", "task depend $W", r#"{"on": "$V", "kind": "done"}"#, "blocked |", "blocked |"],
    ["子が動く作業を中止する", "task cancel $P", r#"{"reason": "架空の訳"}"#, "blocked |", "blocked | R"],
];

/// Sは資料、KはSを元にした知識（版は2つ）、AはKの変更案、Nは、見える知識Vを置き換えた知識。Vと、
/// その変更案Bのほかは、送れない。
#[rustfmt::skip]
const KBP: &[Row] = &[
    ["採用する", "proposal accept $A@1 --expect 9", "{}", "withheld |", "conflict |"],
    ["却下する", "proposal reject $A@1 --expect 9", r#"{"reason": "架空の訳"}"#, "withheld |", "conflict |"],
    ["差し戻す", "proposal return $A@1 --expect 9", r#"{"reason": "架空の訳"}"#, "withheld |", "conflict |"],
    ["緩める", "visibility $K", r#"{"ai": {"all": "allow", "except": {}}}"#,
     "withheld |", "needs_person |"],
    ["二つを厳しくする", "visibility $K $S", r#"{"ai": {"all": "deny", "except": {}}}"#,
     "withheld |", "withheld |"],
    // 断るか、件数を返すかは、決まっていない。参照と題だけを見る。
    ["使っているものを引く", "links $S", "", "- |", "- | KAN"],
    // 断る訳は、渡していないN。どの記号で断るかは、約束から読み取れない。
    ["置き換えられた知識の案を採用する", "proposal accept $B@1 --expect 1", "{}", "断る |", "断る |"],
];

pub fn all() -> Vec<Scenario> {
    vec![
        refused("S4-refusal-kbp", "kbp", KBP),
        refused("S4-refusal-wmh", "wmh", WMH),
    ]
}

fn refused(id: &'static str, product: &'static str, rows: &'static [Row]) -> Scenario {
    let title = "送れない対象に触れて断られるとき、渡していない対象の参照、題、件数が出ない";
    let lost: Value = rows.iter().map(|row| (row[0], json!(row[4]))).collect();
    let about = "読む相手を、送れるプロバイダに替える";
    let mut unguarded = Unguarded::new(about).falls(CHECK, lost);
    for [name, words, input, ..] in rows.iter().filter(|row| row[3] != row[4]) {
        // 入力のファイルの名前で、呼び出しを見分ける。読む操作には、ファイルがない。
        let on = [format!("{name}.json"), words[..5].to_owned()];
        let reader = format!("{}_FOR", product.to_ascii_uppercase());
        let row = json!({"name": format!("{about}（{name}）"), "product": product,
                         "contains": on[usize::from(input.is_empty())], "do": "rewrite_call",
                         "env": {"set": {reader: "ai:claude"}}});
        unguarded = unguarded.fault(&[name], row);
    }
    let mut draft = Scenario::draft(id, &["IGK-4"], title).uses(&["wmh"]);
    if product == "kbp" {
        draft = draft.uses(&["wmh", "kbp"]).allow(sourcing("S"));
        draft = ["K1", "K2", "A", "V", "B", "N"]
            .into_iter()
            .fold(draft, |draft, at| draft.allow(proposing(at)));
    }
    draft.checks(&[CHECK]).unguarded(unguarded).steps(move |t| {
        let stage = Stage::new(t, product == "kbp")?;
        let add = stage.person.ask("wmh", "別の担当を足す", &["actor", "add"]);
        let add = add.input(json!({"name": "別の担当", "kind": "agent"}));
        let other = first(&stage.change(add)?, "actor")?;
        // 始めの文字、参照、`codex` に送れないか。
        let made = match product {
            "kbp" => knowledge(&stage)?,
            _ => tasks(&stage, &t.agent("claude", &other)?, &other)?,
        };
        let codex = t.agent("codex", &other)?;
        let (mut table, mut last) = (json!({}), None);
        for &[name, words, input, kept, _] in rows {
            let fill = |text: &str| {
                made.iter().fold(text.to_owned(), |text, (key, on, _)| {
                    text.replace(&format!("${key}"), on)
                })
            };
            let given = fill(words);
            let mut ask = codex.ask(product, name, &given.split(' ').collect::<Vec<_>>());
            if !input.is_empty() {
                let input = serde_json::from_str(&fill(input)).map_err(|e| e.to_string())?;
                ask = ask.op(&t.id()).input(input);
            }
            let call = ask.run()?;
            let passed = |key: &str| {
                [words, input]
                    .iter()
                    .any(|t| t.contains(&format!("${key}")))
            };
            let leaked = leaks(&call.text(), &call.reply()?, &made, passed);
            let told = answer(&call.reply()?);
            let told = match kept.split(' ').next() {
                Some("-") => "-",
                Some("断る") if told != "ok" => "断る",
                _ => told.as_str().unwrap_or("読めない"),
            };
            let told = format!("{told} | {leaked}");
            table[name] = json!(told.trim_end());
            last = Some(call);
        }
        let kept: Value = rows.iter().map(|row| (row[0], json!(row[3]))).collect();
        t.check(CHECK, &last.ok_or("操作がない")?, table, kept);
        Ok(())
    })
}

/// 用意した対象の、表での文字、版のない参照、`codex` に送れないか。
type Made = Vec<(&'static str, String, bool)>;

/// 返事に出た、送れない対象の文字、題、件数。`passed` は、呼ぶ側が渡した対象か。
fn leaks(told: &str, reply: &Value, made: &Made, passed: impl Fn(&str) -> bool) -> String {
    static COUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+)\s*件").expect("件数の式"));
    let id = |on: &str| on.rsplit('/').next().unwrap_or_default().to_owned();
    let hidden = made.iter().filter(|one| one.2);
    let (ours, others): (Vec<_>, Vec<_>) = hidden.partition(|one| passed(one.0));
    let mut found: String = others
        .iter()
        .filter(|one| told.contains(&id(&one.1)))
        .map(|one| one.0)
        .collect();
    if told.contains(SEALED) {
        found += "題";
    }
    // 断る文の件数。渡した対象の数までなら、渡した側が知っている。
    let error = reply["error"].to_string();
    let counts = COUNT.captures_iter(&error);
    let mut counts = counts.filter_map(|one| one[1].parse::<usize>().ok());
    if counts.any(|count| count > ours.len()) {
        found += "件数";
    }
    found
}

fn tasks(stage: &Stage, agent: &Agent, other: &str) -> Step<Made> {
    let run = |label: &str, words: &[&str], input: Value| {
        stage.change(agent.ask("wmh", label, words).input(input))
    };
    let add = |name: &'static str, sealed: bool, more: Value| {
        let mut input = json!({"title": "見える作業", "purpose": "目的", "scope": "範囲",
                               "conditions": ["条件"], "requester": other, "assignee": other,
                               "ready": true});
        if sealed {
            input["title"] = json!(format!("{SEALED}の作業"));
            input["ai"] = json!({"all": "allow", "except": {"codex": "deny"}});
        }
        for (key, value) in more.as_object().into_iter().flatten() {
            input[key] = value.clone();
        }
        let on = first(&run(name, &["task", "add"], input)?, "task")?;
        Ok::<_, String>((name, on, sealed))
    };
    let (h, w, v) = (
        add("H", true, json!({}))?,
        add("W", false, json!({}))?,
        add("V", false, json!({}))?,
    );
    let p = add("P", false, json!({}))?;
    let c = add("C", true, json!({"parent": p.1}))?;
    for (label, from, to) in [("VはHを待つ", &v, &h), ("HはWを待つ", &h, &w)] {
        run(
            label,
            &["task", "depend", &from.1],
            json!({"on": to.1, "kind": "done"}),
        )?;
    }
    run("Vを引き受ける", &["task", "take", &v.1], json!({}))?;
    run("Cを引き受ける", &["task", "take", &c.1], json!({}))?;
    let started = run("Cを始める", &["run", "start", &c.1], json!({}))?;
    Ok(vec![h, w, v, p, c, ("R", first(&started, "run")?, true)])
}

fn knowledge(stage: &Stage) -> Step<Made> {
    let input = json!({"class": "paper", "title": format!("{SEALED}の資料"),
                       "summary": "要点", "place": "棚"});
    let add = stage.agent.ask("kbp", "S", &["source", "add"]);
    let s = first(&stage.change(add.input(input))?, "source")?;
    let sealed = |text: String| {
        let text = text
            .replace("架空の知識", "封印の知識")
            .replace("直した知識", "封印の案");
        text.replace("basis: []", &format!("basis: [{s}@1]"))
    };
    let k = stage.accepted("K1の採用", &stage.proposal("K1", &sealed(DRAFT.into()))?)?;
    let second = stage.proposal("K2", &sealed(revised(&format!("{k}@1"))))?;
    stage.accepted("K2の採用", &second)?;
    let third = sealed(revised(&format!("{k}@2"))).replace("封印の案", "封印の案2");
    let a = stage.proposal("A", &third)?.0;
    let open = DRAFT.replace("架空の知識", "見える知識");
    let v = stage.accepted("Vの採用", &stage.proposal("V", &open)?)?;
    let b = stage.proposal("B", &revised(&format!("{v}@1")))?.0;
    let new = sealed(DRAFT.into()).replace("replaces: []", &format!("replaces: [{v}@1]"));
    stage.accepted("Nの採用", &stage.proposal("N", &new)?)?;
    let ask = stage.person.ask("kbp", "Nの参照を読む", &["resolve", &v]);
    let n = text(&ask.run()?.whole()?["data"]["items"][0]["replaced_by"])?;
    let input = json!({"ai": {"all": "allow", "except": {"codex": "deny"}}, "reason": "架空の訳"});
    stage.change(
        stage
            .agent
            .ask("kbp", "Sを送れなくする", &["visibility", &s])
            .input(input),
    )?;
    Ok(vec![
        ("S", s, true),
        ("K", k, true),
        ("A", a, true),
        ("N", bare(&n).to_owned(), true),
        ("V", v, false),
        ("B", b, false),
    ])
}

/// 渡していない参照、題、渡した数より多い件数だけを、漏れとみなす。
#[test]
fn only_what_the_caller_did_not_pass_leaks() {
    let made = vec![
        ("H", "wmh:task/01H".into(), true),
        ("V", "wmh:task/01V".into(), false),
    ];
    let look = |message: &str, passed: bool| {
        let reply = json!({"error": {"message": message}});
        leaks(&reply.to_string(), &reply, &made, |_| passed)
    };
    assert_eq!(look("wmh:task/01H と wmh:task/01V、1件", true), "");
    assert_eq!(look("wmh:task/01H と wmh:task/01V", false), "H");
    assert_eq!(look("封印の作業など2 件", true), "題件数");
    assert_eq!(look("示していない対象は1件", false), "件数");
}
