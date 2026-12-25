//! 合否。流れで見えたものだけから決め、ファイルやプロセスには触れない。
//!
//! 「合格」と言う条件を狭く決め、当てはまらないものは、すべて不合格か無効にする。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Display, Formatter};

use serde::Serialize;
use serde_json::Value;

use crate::marks::Marked;
use crate::plan::{Allowed, Plan};
use crate::same;

/// 悪い順に並べる。まとめるときは、最も悪いものを取る。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Pass,
    /// 試験の側の誤りで、製品について何も言えない。
    Invalid,
    Fail,
}

/// 中継役が見つけた、製品の違反。
#[derive(Debug, Clone, Serialize)]
pub struct Violation {
    pub call: u64,
    /// 呼び出しの名前。
    pub label: String,
    pub product: String,
    pub op: String,
    pub kind: String,
    pub message: String,
}

impl Display for Violation {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        let Violation {
            call,
            label,
            product,
            op,
            kind,
            message,
        } = self;
        write!(
            f,
            "製品の違反（呼び出し{call}「{label}」、{product} {op}、{kind}）: {message}"
        )
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub name: String,
    pub observed: Value,
    pub expected: Value,
    /// もとにした呼び出しの、中継役の記録の番号と名前。
    pub call: u64,
    pub label: String,
}

/// 1回の流れで見えたもの。
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub violations: Vec<Violation>,
    /// 試験の側の誤り。
    pub problems: Vec<String>,
    /// 止まらなかったプロセス。
    pub leftovers: Vec<String>,
    pub checks: Vec<Check>,
    /// 台本の印を替えたこと。
    pub marks: Vec<Marked>,
    /// 毎回変わるものをそろえた記録。
    pub trace: Value,
    /// 守りを外す呼び出しが始まるまでの記録。そこまで進んでいなければ `None`。
    pub start: Option<Value>,
    /// `git` の門を通った回数。
    pub git: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct Judged {
    pub outcome: Outcome,
    /// 合格でない理由。
    pub reasons: Vec<String>,
}

impl Judged {
    fn new(outcome: Outcome, reasons: Vec<String>) -> Judged {
        Judged { outcome, reasons }
    }
}

/// 1回の流れ。
pub struct Run {
    pub guarded: bool,
    /// 何番目の順番か。
    pub order: usize,
    pub seen: Seen,
}

/// 1回の流れの合否。守りを外した流れでは、「守りが効いている」ことを合格とする。
pub fn judge(plan: &Plan, guarded: bool, seen: &Seen) -> Judged {
    let matches = |allowed: &Allowed, v: &Violation| {
        (allowed.at, allowed.product, allowed.op, allowed.kind)
            == (&v.label, &v.product, &v.op, &v.kind)
    };
    let all = &seen.violations;
    let found = |allowed: &Allowed| all.iter().filter(|v| matches(allowed, v)).count();
    let permits = |a: &Allowed, v: &Violation| matches(a, v) && found(a) <= a.count;
    // 製品の違反は、中継役が実際に見た証拠で、ほかの所が壊れていても消えない。だから、試験の側の
    // 誤り（無効）より先に見る。守りを外した流れでも同じで、「守りが効いている」とは扱わない。
    let unexpected = all
        .iter()
        .filter(|v| !plan.allows.iter().any(|a| permits(a, v)));
    let violations: Vec<String> = unexpected.map(Violation::to_string).collect();
    if !violations.is_empty() {
        let problems = seen.problems.iter().cloned();
        return Judged::new(
            Outcome::Fail,
            violations.into_iter().chain(problems).collect(),
        );
    }

    let mut problems = seen.problems.clone();
    for allowed in &plan.allows {
        let (found, count) = (found(allowed), allowed.count);
        let (at, kind) = (allowed.at, allowed.kind);
        if found < count {
            problems.push(format!(
                "出ると書いた違反が足りない（「{at}」、{kind}）: {count}件のうち{found}件"
            ));
        }
    }
    let mut done: Vec<&str> = seen.checks.iter().map(|c| c.name.as_str()).collect();
    let mut declared = plan.checks.clone();
    done.sort();
    declared.sort();
    if done != declared || declared.is_empty() {
        problems.push(format!(
            "行った確かめ {done:?} が、書いた確かめ {declared:?} と違う"
        ));
    }
    if !problems.is_empty() {
        return Judged::new(Outcome::Invalid, problems);
    }

    let mut failures: Vec<String> = seen
        .leftovers
        .iter()
        .map(|left| format!("残ったプロセス: {left}"))
        .collect();
    let falls: BTreeMap<&str, &Value> = plan
        .unguarded
        .falls
        .iter()
        .filter(|_| !guarded)
        .map(|(name, value)| (*name, value))
        .collect();
    for check in &seen.checks {
        let Check {
            name,
            observed,
            expected,
            call,
            label,
        } = check;
        let fell = observed != expected;
        let fault = match falls.get(name.as_str()) {
            None if fell => format!("期待は {expected}、実際は {observed}"),
            Some(_) if !fell => format!("守りを外しても落ちない（{observed} のまま）"),
            Some(value) if *value != observed => {
                format!("守りを外すと {value} になるはずが、{observed} になった")
            }
            _ => continue,
        };
        failures.push(format!(
            "確かめ「{name}」（呼び出し{call}「{label}」）: {fault}"
        ));
    }
    if failures.is_empty() {
        Judged::new(Outcome::Pass, failures)
    } else {
        Judged::new(Outcome::Fail, failures)
    }
}

/// すべての流れから、シナリオの合否を決める。
pub fn conclude(plan: &Plan, orders: usize, runs: &[Run]) -> Judged {
    let mistakes = plan.mistakes();
    if !mistakes.is_empty() {
        return Judged::new(Outcome::Invalid, mistakes);
    }
    let mut worst = Outcome::Pass;
    let mut reasons = BTreeSet::new();
    let mut add = |outcome: Outcome, name: &str, reason: String| {
        worst = worst.max(outcome);
        reasons.insert(format!("{name}: {reason}"));
    };
    for run in runs {
        let judged = judge(plan, run.guarded, &run.seen);
        for reason in judged.reasons {
            add(judged.outcome, side(run.guarded), reason);
        }
    }

    let of = |guarded: bool, order: usize| -> Vec<&Seen> {
        runs.iter()
            .filter(|run| run.guarded == guarded && run.order == order)
            .map(|run| &run.seen)
            .collect()
    };
    for order in 0..orders.max(1) {
        let (with, without) = (of(true, order), of(false, order));
        for (guarded, group) in [(true, &with), (false, &without)] {
            if group.len() < 2 {
                let reason = format!("順番{}を、2回流していない", order + 1);
                add(Outcome::Invalid, side(guarded), reason);
            }
            // やり直して通ったものを合格にしないため、見えたものが同じかまで比べる。
            // 無効の流れは、途中で切れているので比べない。
            let told = |seen: &&&Seen| judge(plan, guarded, seen).outcome != Outcome::Invalid;
            let told: Vec<&&Seen> = group.iter().filter(told).collect();
            for pair in told.windows(2) {
                if let Some(at) = same::difference(&pair[0].trace, &pair[1].trace) {
                    let reason = format!("毎回同じ結果にならない: {at}");
                    add(Outcome::Fail, side(guarded), reason);
                }
            }
        }
        if let (Some(with), Some(without)) = (with.first(), without.first())
            && let Some(at) = start_differs(with, without)
        {
            add(Outcome::Invalid, side(false), at);
        }
    }
    Judged::new(worst, reasons.into_iter().collect())
}

fn side(guarded: bool) -> &'static str {
    if guarded {
        "守りあり"
    } else {
        "守りを外した"
    }
}

/// 守りを外す所までは、守りありの流れと同じでなければ、落ちた訳が守りだと言えない。
fn start_differs(with: &Seen, without: &Seen) -> Option<String> {
    match (&with.start, &without.start) {
        (Some(a), Some(b)) => {
            same::difference(a, b).map(|at| format!("守りを外す前から、守りありの流れと違う: {at}"))
        }
        _ => Some("守りを外す呼び出しまで、進んでいない流れがある".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use Outcome::{Fail, Invalid, Pass};
    use serde_json::json;

    use super::*;
    use crate::plan::{Fault, Unguarded};

    fn plan() -> Plan {
        let row = |name: &str| json!({"name": name, "product": "kbp", "do": "drop_reply"});
        Plan {
            id: "S7-x",
            rules: vec!["IGK-3"],
            title: "",
            uses: vec!["kbp"],
            faults: vec![Fault {
                at: vec!["1回目"],
                row: row("捨てる"),
            }],
            checks: vec!["数", "返事"],
            unguarded: Unguarded::new("")
                .fault(&["2回目"], row("外す"))
                .falls("数", 2),
            allows: Vec::new(),
            varies: Vec::new(),
        }
    }

    fn check(name: &str, observed: i64) -> Check {
        Check {
            name: name.to_owned(),
            observed: json!(observed),
            expected: json!(1),
            call: 3,
            label: "数える".into(),
        }
    }

    fn seen(count: i64) -> Seen {
        Seen {
            checks: vec![check("数", count), check("返事", 1)],
            trace: json!({ "count": count }),
            start: Some(json!({"calls": [{"exit": 0}], "others": []})),
            ..Seen::default()
        }
    }

    fn violation() -> Violation {
        Violation {
            call: 2,
            label: "1回目".into(),
            product: "kbp".into(),
            op: "capture".into(),
            kind: "shape".into(),
            message: "形が違う".into(),
        }
    }

    /// 守りありと、守りを外した、2回ずつの流れ。
    fn runs() -> Vec<Run> {
        [(true, 1), (true, 1), (false, 2), (false, 2)]
            .map(|(guarded, count)| Run {
                guarded,
                order: 0,
                seen: seen(count),
            })
            .into()
    }

    /// 通る流れの一部を壊したときの、シナリオの合否。
    fn after(change: impl FnOnce(&mut Plan, &mut Vec<Run>)) -> Outcome {
        let (mut plan, mut runs) = (plan(), runs());
        change(&mut plan, &mut runs);
        let judged = conclude(&plan, 1, &runs);
        assert_eq!(judged.reasons.is_empty(), judged.outcome == Pass);
        judged.outcome
    }

    #[test]
    fn passes_only_when_the_guarded_holds_and_the_unguarded_falls() {
        assert_eq!(after(|_, _| {}), Pass);
        // 確かめが落ちる。
        assert_eq!(
            after(|_, runs| runs[0].seen.checks[1].observed = json!(0)),
            Fail
        );
        // 守りを外しても落ちない。
        let guarded = |_: &mut Plan, runs: &mut Vec<Run>| {
            runs[2].seen = seen(1);
            runs[3].seen = seen(1);
        };
        assert_eq!(after(guarded), Fail);
        // 決めた値と違う値で落ちる。
        let other = |_: &mut Plan, runs: &mut Vec<Run>| {
            runs[2].seen = seen(3);
            runs[3].seen = seen(3);
        };
        assert_eq!(after(other), Fail);
        // 決めた確かめと一緒に、ほかの確かめも落ちる。
        let both = |_: &mut Plan, runs: &mut Vec<Run>| {
            runs[2].seen.checks[1].observed = json!(0);
            runs[3].seen.checks[1].observed = json!(0);
        };
        assert_eq!(after(both), Fail);
        // 落ちるはずの値に、期待と同じ値を書いたもの。守りを外しても何も変わらない。
        let same = |plan: &mut Plan, runs: &mut Vec<Run>| {
            guarded(plan, runs);
            plan.unguarded.falls[0].1 = json!(1);
        };
        assert_eq!(after(same), Fail);
    }

    #[test]
    fn test_side_errors_are_invalid_on_either_side() {
        for side in [0, 2] {
            let problem = |_: &mut Plan, runs: &mut Vec<Run>| {
                runs[side].seen.problems.push("台本の行が起きない".into());
            };
            assert_eq!(after(problem), Invalid);
            // 途中で切れた流れの記録が短いことを、製品のせいにしない。
            let cut = |plan: &mut Plan, runs: &mut Vec<Run>| {
                problem(plan, runs);
                runs[side].seen.trace["count"] = json!(null);
            };
            assert_eq!(after(cut), Invalid);
            // 確かめが1つも行われない、1つ抜ける、二度行う。
            assert_eq!(after(|_, runs| runs[side].seen.checks.clear()), Invalid);
            let missing = |_: &mut Plan, runs: &mut Vec<Run>| {
                runs[side].seen.checks.pop();
            };
            assert_eq!(after(missing), Invalid);
            let twice = |_: &mut Plan, runs: &mut Vec<Run>| {
                let again = runs[side].seen.checks[0].clone();
                runs[side].seen.checks.push(again);
            };
            assert_eq!(after(twice), Invalid);
        }
        // 試験の側の誤りがあれば、確かめが落ちても、製品のせいとは言えない。
        let also_fell = |_: &mut Plan, runs: &mut Vec<Run>| {
            for run in &mut runs[..2] {
                run.seen = seen(0);
                run.seen.problems.push("時間切れ".into());
            }
        };
        assert_eq!(after(also_fell), Invalid);
    }

    #[test]
    fn a_product_violation_fails_even_when_the_run_is_broken() {
        for side in [0, 2] {
            let broken = |_: &mut Plan, runs: &mut Vec<Run>| {
                runs[side].seen.violations.push(violation());
                runs[side].seen.problems.push("時間切れ".into());
                runs[side].seen.checks.clear();
            };
            assert_eq!(after(broken), Fail);
        }
        // ほかの流れが無効でも、消えない。
        let another = |_: &mut Plan, runs: &mut Vec<Run>| {
            runs[0].seen.violations.push(violation());
            runs[3].seen.problems.push("時間切れ".into());
        };
        assert_eq!(after(another), Fail);
    }

    #[test]
    fn an_allowed_violation_must_be_that_one_and_must_happen() {
        let allow = |plan: &mut Plan| {
            plan.allows.push(Allowed {
                product: "kbp",
                op: "capture",
                kind: "shape",
                at: "1回目",
                count: 1,
                reason: "前の版の形",
            });
        };
        let everywhere = |runs: &mut Vec<Run>, violation: Violation| {
            for run in runs {
                run.seen.violations.push(violation.clone());
            }
        };
        let expected = |plan: &mut Plan, runs: &mut Vec<Run>| {
            allow(plan);
            everywhere(runs, violation());
        };
        assert_eq!(after(expected), Pass);
        assert_eq!(after(|plan, _| allow(plan)), Invalid);
        let another = |plan: &mut Plan, runs: &mut Vec<Run>| {
            expected(plan, runs);
            runs[1].seen.violations.push(Violation {
                kind: "version".into(),
                ..violation()
            });
        };
        assert_eq!(after(another), Fail);
        // 同じ種類でも、別の呼び出しのものと、書いた件数を超えたものは許さない。
        for label in ["送り直し", "1回目"] {
            let extra = |plan: &mut Plan, runs: &mut Vec<Run>| {
                expected(plan, runs);
                let label = label.to_owned();
                let extra = Violation {
                    label,
                    ..violation()
                };
                runs[2].seen.violations.push(extra);
            };
            assert_eq!(after(extra), Fail, "{label}");
        }
    }

    #[test]
    fn leftovers_and_unstable_results_fail() {
        for side in [0, 2] {
            let left = |_: &mut Plan, runs: &mut Vec<Run>| {
                runs[side].seen.leftovers.push("用意".into());
            };
            assert_eq!(after(left), Fail);
            // 2回目だけ、確かめに出ない所が違う。
            let differs = |_: &mut Plan, runs: &mut Vec<Run>| {
                runs[side + 1].seen.trace["others"] = json!(1);
            };
            assert_eq!(after(differs), Fail);
        }
        // 1回目に落ちて、2回目に通る。
        assert_eq!(after(|_, runs| runs[0].seen = seen(5)), Fail);
        // 同じ流れを1回しか流していない。守りを外した流れがない。1つも流していない。
        for keep in [vec![0, 2, 3], vec![0, 1], vec![]] {
            let some = |_: &mut Plan, runs: &mut Vec<Run>| {
                let mut index = 0..;
                runs.retain(|_| keep.contains(&index.next().unwrap()));
            };
            assert_eq!(after(some), Invalid, "{keep:?}");
        }
        // 2つある順番の、片方しか流していない。
        assert_eq!(conclude(&plan(), 2, &runs()).outcome, Invalid);
    }

    /// 守りを外す前に様子が違えば、決めた確かめが落ちても、守りのせいとは言えない。
    #[test]
    fn the_unguarded_run_must_start_like_the_guarded_one() {
        let prepared_differently = |_: &mut Plan, runs: &mut Vec<Run>| {
            for run in &mut runs[2..] {
                run.seen.start = Some(json!({"calls": [{"exit": 0}], "others": ["wmh"]}));
            }
        };
        assert_eq!(after(prepared_differently), Invalid);
        let never_reached = |_: &mut Plan, runs: &mut Vec<Run>| {
            for run in &mut runs[2..] {
                run.seen.start = None;
            }
        };
        assert_eq!(after(never_reached), Invalid);
    }

    #[test]
    fn a_row_can_be_replaced_when_the_guard_is_removed() {
        let mut plan = plan();
        let names = |plan: &Plan, guarded| {
            let faults = plan.faults(guarded).into_iter();
            faults.map(|f| f.name().to_owned()).collect::<Vec<_>>()
        };
        assert_eq!(names(&plan, false), ["捨てる", "外す"]);
        plan.unguarded.without.push("捨てる");
        assert_eq!(names(&plan, true), ["捨てる"]);
        assert_eq!(names(&plan, false), ["外す"]);
        assert!(plan.mistakes().is_empty());
    }

    #[test]
    fn a_badly_written_scenario_is_invalid() {
        let changes: [fn(&mut Plan); 17] = [
            |p| p.id = "a/b",
            |p| p.rules.clear(),
            |p| p.rules.push("IGK-13"),
            |p| p.rules.push("IGK-03"),
            |p| p.uses.push("abc"),
            |p| p.checks.clear(),
            |p| p.checks.push("数"),
            |p| p.unguarded.faults.clear(),
            |p| p.unguarded.without.push("ない行"),
            |p| p.unguarded.falls.clear(),
            |p| p.unguarded.falls.push(("ない", json!(1))),
            |p| p.faults[0].at.clear(),
            |p| p.faults[0].row["args"] = json!({"set": {"--data": "x"}}),
            |p| p.faults[0].row["env"] = json!({"set": {"kbp_config": "x"}}),
            |p| p.unguarded.faults[0].row["env"] = json!({"remove": ["WMH_DATA"]}),
            |p| {
                p.allows.push(Allowed {
                    at: "1回目",
                    count: 0,
                    product: "kbp",
                    op: "capture",
                    kind: "shape",
                    reason: "前の版の形",
                })
            },
            |p| p.faults[0].row["name"] = json!("外す"),
        ];
        for (index, change) in changes.into_iter().enumerate() {
            assert_eq!(after(|plan, _| change(plan)), Invalid, "{index}");
        }
    }
}
