//! 中継役の記録を読み、製品の違反と、試験の側の誤りに分ける。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::plan::Plan;
use crate::same::Leveler;
use crate::verdict::Violation;

/// 代役の誤りの終了コードと、標準エラーの始まり。
const STAND_IN_ERROR: (i64, &str) = (70, "代役の誤り:");

/// 1つの流れの間に、中継役が残したもの。
#[derive(Default)]
pub struct Left {
    /// `calls.jsonl` の行。
    pub rows: Vec<Value>,
    /// `faults-state.json`。
    pub counts: Map<String, Value>,
    /// `relay-errors.jsonl` の行。
    pub errors: Vec<Value>,
}

/// 進行役がしたこと。
#[derive(Default)]
pub struct Did {
    /// 進行役の呼び出しの番号と名前。ここにない番号は、製品が自分から行った呼び出し。
    pub labels: BTreeMap<u64, String>,
    /// 進行役が止めたので、終わりの行がなくてよい呼び出し。
    pub killed: BTreeSet<u64>,
}

/// 流れの途中で読む、記録の行。今書いている途中の行は、除く。
pub fn rows(records: &Path) -> Result<Vec<Value>, String> {
    let text = read(&records.join("calls.jsonl"))?.unwrap_or_default();
    parse(text.rfind('\n').map_or("", |end| &text[..end]))
}

fn parse(text: &str) -> Result<Vec<Value>, String> {
    let parsed = text.lines().map(serde_json::from_str);
    parsed
        .collect::<Result<_, _>>()
        .map_err(|e| format!("中継役の記録に、読めない行がある: {e}"))
}

fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("中継役の記録を読めない: {e}")),
    }
}

impl Left {
    /// すべてのプロセスが止まってから読む。
    pub fn read(place: &Path) -> Result<Left, String> {
        let records = place.join("records");
        let counts = match read(&records.join("faults-state.json"))? {
            Some(text) => serde_json::from_str(&text)
                .map_err(|e| format!("台本の回数の控えの形が違う: {e}"))?,
            None => Map::new(),
        };
        let rows = read(&records.join("calls.jsonl"))?.unwrap_or_default();
        Ok(Left {
            rows: parse(&rows)?,
            counts,
            errors: errors(place)?,
        })
    }

    fn with_event(&self, event: &str) -> impl Iterator<Item = (u64, &Value)> {
        let rows = self.rows.iter().filter(move |row| row["event"] == event);
        rows.map(|row| (row["call"].as_u64().unwrap_or_default(), row))
    }

    /// 製品の違反と、試験の側の誤り。
    pub fn examine(&self, plan: &Plan, guarded: bool, did: &Did) -> (Vec<Violation>, Vec<String>) {
        let (mut violations, mut problems) = (Vec::new(), Vec::new());
        let ends: BTreeMap<u64, &Value> = self.with_event("end").collect();
        let starts: BTreeMap<u64, &Value> = self.with_event("start").collect();
        for (call, start) in &starts {
            if !ends.contains_key(call) && !did.killed.contains(call) {
                let what = format!("{} {}", text(&start["product"]), text(&start["args"][0]));
                problems.push(format!(
                    "呼び出し{call}（{what}）が、終わりまで記録されていない"
                ));
            }
        }
        for (call, end) in &ends {
            let product = starts.get(call).map_or("", |start| text(&start["product"]));
            if let Some(error) = end["error"].as_str() {
                problems.push(format!("呼び出し{call}で、中継役の誤り: {error}"));
            }
            let stderr = text(&end["stderr"]);
            if end["exit"] == STAND_IN_ERROR.0 && stderr.contains(STAND_IN_ERROR.1) {
                // 代役の誤りの返事は、約束の形にも合わないが、製品の違反ではない。
                problems.push(format!("呼び出し{call}で、{}", stderr.trim()));
                continue;
            }
            let found = end["check"]["violations"].as_array();
            for found in found.into_iter().flatten() {
                let kind = text(&found["kind"]);
                let mut message = format!("{}: {}", text(&found["at"]), text(&found["message"]));
                if matches!(kind, "caller_input" | "unknown_op") {
                    // 呼んだ側の誤り。
                    if let Some(label) = did.labels.get(call) {
                        problems.push(format!(
                            "呼び出し{call}（{label}）の呼び方の誤り: {message}"
                        ));
                        continue;
                    }
                    message.insert_str(0, "呼んだ製品の誤り。");
                }
                violations.push(Violation {
                    call: *call,
                    product: product.to_owned(),
                    op: text(&end["check"]["op"]).to_owned(),
                    kind: kind.to_owned(),
                    message,
                });
            }
        }
        for error in &self.errors {
            let (product, message) = (text(&error["product"]), text(&error["error"]));
            problems.push(format!("中継役の誤り（{product}）: {message}"));
        }
        problems.extend(self.faults(plan, guarded, did, &ends));
        (violations, problems)
    }

    /// 台本の行が、書いた呼び出しで、書いた回数だけ起きたか。
    fn faults(
        &self,
        plan: &Plan,
        guarded: bool,
        did: &Did,
        ends: &BTreeMap<u64, &Value>,
    ) -> Vec<String> {
        let mut problems = Vec::new();
        let faults = plan.faults(guarded);
        let mut hits: BTreeSet<(&str, &str)> = BTreeSet::new();
        for (call, start) in self.with_event("start") {
            let Some(name) = start["fault"].as_str() else {
                continue;
            };
            let label = did.labels.get(&call).map_or("製品からの呼び出し", |l| l);
            let expected = faults.iter().find(|f| f.name() == name);
            if !expected.is_some_and(|f| f.at.contains(&label)) {
                problems.push(format!(
                    "台本の行「{name}」が、書いていない呼び出し{call}（{label}）で起きた"
                ));
            }
            hits.insert((name, label));
        }
        for fault in &faults {
            let name = fault.name();
            for label in fault.at.iter().filter(|l| !hits.contains(&(name, **l))) {
                problems.push(format!("台本の行「{name}」が、「{label}」で起きていない"));
            }
            let count = &self.counts.get(name).unwrap_or(&Value::Null);
            let number = |key: &str| count[key].as_u64().unwrap_or(0);
            let (applied, missed) = (number("applied"), number("missed"));
            let times = count["times"].as_u64();
            if applied < times.unwrap_or(1) || (times.is_some() && missed > 0) {
                problems.push(format!(
                    "台本の行「{name}」が、書いた回数だけ起きていない（起きた {applied}、空振り {missed}）"
                ));
            }
            // 中継役は、本物が断った返事も捨てる。それでは「保存の後」を試したことにならない。
            let dropped = ends.iter().filter(|(_, end)| end["fault"] == name);
            for (call, end) in dropped.filter(|_| fault.row["do"] == "drop_reply") {
                if end["exit"] != 0 {
                    problems.push(format!(
                        "呼び出し{call}の返事を捨てたが、本物は成功していない（終了コード {}）",
                        end["exit"]
                    ));
                }
            }
        }
        problems
    }

    /// 2回流した結果を比べるための記録。
    pub fn trace(&self, plan: &Plan, did: &Did, leveler: &mut Leveler) -> Value {
        let ends: BTreeMap<u64, &Value> = self.with_event("end").collect();
        let mut calls = Vec::new();
        let mut others: BTreeMap<String, u64> = BTreeMap::new();
        for (call, start) in self.with_event("start") {
            let end = ends.get(&call).copied().unwrap_or(&Value::Null);
            if let Some(label) = did.labels.get(&call) {
                let mut row = json!({"label": label});
                for key in ["product", "args", "env", "input", "fault"] {
                    row[key] = leveler.value(&start[key]);
                }
                for key in ["exit", "stdout", "stderr", "sent", "called"] {
                    row[key] = leveler.value(&end[key]);
                }
                calls.push(row);
                continue;
            }
            // 製品が自分から行う呼び出しは、順番が変わり得るので、数だけを比べる。
            let product = text(&start["product"]);
            let op = end["check"]["op"]
                .as_str()
                .unwrap_or(text(&start["args"][0]));
            let varies = |v: &crate::plan::Varies| v.product == product && v.op == op;
            if !plan.varies.iter().any(varies) {
                *others
                    .entry(format!("{product} {op} {}", end["exit"]))
                    .or_default() += 1;
            }
        }
        json!({"calls": calls, "others": others})
    }
}

/// `relay-errors.jsonl` の行。
pub fn errors(place: &Path) -> Result<Vec<Value>, String> {
    parse(&read(&place.join("relay/relay-errors.jsonl"))?.unwrap_or_default())
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{Fault, Unguarded, Varies};

    fn plan() -> Plan {
        let row = json!({"name": "捨てる", "product": "kbp", "op": "capture", "do": "drop_reply"});
        Plan {
            id: "S7-x",
            rules: vec!["IGK-3"],
            title: "",
            uses: vec!["kbp"],
            faults: vec![Fault {
                at: vec!["1回目"],
                row,
            }],
            checks: vec!["数"],
            unguarded: Unguarded::new("").fault(&["2回目"], json!({"name": "外す"})),
            allows: Vec::new(),
            varies: Vec::new(),
        }
    }

    /// 1が進行役の呼び出し（返事を捨てた）、2が製品からの呼び出し。
    fn left() -> (Left, Did) {
        let start = |call: u64| json!({"event": "start", "call": call, "product": "kbp", "args": ["capture"]});
        let end = |call: u64| {
            json!({"event": "end", "call": call, "exit": 0, "stdout": "{}", "stderr": "",
                   "check": {"op": "capture", "violations": []}})
        };
        let mut rows = vec![start(1), start(2), end(2), end(1)];
        rows[0]["fault"] = json!("捨てる");
        rows[3]["fault"] = json!("捨てる");
        let counts =
            json!({"捨てる": {"matched": 1, "used": 1, "applied": 1, "missed": 0, "times": 1}});
        let left = Left {
            rows,
            counts: counts.as_object().unwrap().clone(),
            errors: Vec::new(),
        };
        let did = Did {
            labels: [(1, "1回目".to_owned())].into(),
            killed: BTreeSet::new(),
        };
        (left, did)
    }

    /// 一部を変えたときの、違反と、試験の側の誤り。
    fn after(change: impl FnOnce(&mut Left, &mut Did)) -> (Vec<Violation>, Vec<String>) {
        let (mut left, mut did) = left();
        change(&mut left, &mut did);
        left.examine(&plan(), true, &did)
    }

    #[track_caller]
    fn is_problem(why: &str, change: impl FnOnce(&mut Left, &mut Did)) {
        let (violations, problems) = after(change);
        assert!(violations.is_empty(), "{violations:?}");
        assert!(
            problems.iter().any(|p| p.contains(why)),
            "{why}: {problems:?}"
        );
    }

    #[test]
    fn a_clean_record_has_nothing_to_say() {
        let (violations, problems) = after(|_, _| {});
        assert!(violations.is_empty() && problems.is_empty(), "{problems:?}");
    }

    #[test]
    fn every_fault_must_happen_where_it_was_written() {
        // 起きた回数が足りない。空振りした。回数の控えがない。
        is_problem("起きた 0", |left, _| {
            left.counts["捨てる"]["applied"] = json!(0)
        });
        is_problem("空振り 1", |left, _| {
            left.counts["捨てる"]["missed"] = json!(1)
        });
        is_problem("起きた 0", |left, _| left.counts.clear());
        is_problem("起きた 1", |left, _| {
            left.counts["捨てる"]["times"] = json!(2)
        });
        // 別の呼び出しに当たった。製品からの呼び出しに当たった。
        is_problem("書いていない呼び出し1（用意）", |_, did| {
            did.labels.insert(1, "用意".into());
        });
        is_problem(
            "書いていない呼び出し2（製品から",
            |left, _| {
                left.rows[1]["fault"] = json!("捨てる");
            },
        );
        is_problem("「1回目」で起きていない", |left, _| {
            left.rows[0].as_object_mut().unwrap().remove("fault");
        });
        // 何回でも使える行は、空振りがあってもよいが、1回は起きること。
        let all = |applied: u64| {
            let (_, problems) = after(|left, _| {
                let count = &mut left.counts["捨てる"];
                *count = json!({"applied": applied, "missed": 1, "times": "all"});
            });
            problems.len()
        };
        assert_eq!((all(1), all(0)), (0, 1));
        // 守りを外した流れでは、その行も起きること。
        let (left, did) = left();
        let (_, problems) = left.examine(&plan(), false, &did);
        assert!(
            problems.iter().any(|p| p.contains("「外す」")),
            "{problems:?}"
        );
    }

    /// 本物が断ったのに返事を捨てると、「保存の後に落ちた」を試さずに通ってしまう。
    #[test]
    fn a_dropped_reply_must_follow_a_success() {
        is_problem("成功していない", |left, _| {
            left.rows[3]["exit"] = json!(3)
        });
    }

    #[test]
    fn broken_relays_and_stand_ins_are_problems_of_the_test() {
        is_problem("終わりまで記録されていない", |left, _| {
            left.rows.pop();
        });
        // 進行役が止めたものは、終わりの行がなくてよい。
        let (_, problems) = after(|left, did| {
            left.rows.remove(2);
            did.killed.insert(2);
        });
        assert!(problems.is_empty(), "{problems:?}");
        is_problem("中継役の誤り", |left, _| {
            left.rows[2]["error"] = json!("放されない");
        });
        is_problem(
            "中継役の誤り（wmh）: 本物の場所がない",
            |left, _| {
                left.errors
                    .push(json!({"product": "wmh", "error": "本物の場所がない"}));
            },
        );
        // 代役が例を返せない。形の違反も付くが、製品のせいにしない。
        is_problem("代役の誤り: 台本が尽きた", |left, _| {
            left.rows[2]["exit"] = json!(70);
            left.rows[2]["stderr"] = json!("代役の誤り: 台本が尽きた\n");
            left.rows[2]["check"]["violations"] =
                json!([{"kind": "output", "at": "stdout", "message": "空"}]);
        });
    }

    #[test]
    fn violations_belong_to_the_side_that_made_them() {
        let with = |row: usize, kind: &str| {
            let found = json!([{"kind": kind, "at": "$.data", "message": "違う"}]);
            after(|left, _| left.rows[row]["check"]["violations"] = found)
        };
        for row in [2, 3] {
            let (violations, problems) = with(row, "shape");
            assert_eq!((violations.len(), problems.len()), (1, 0));
            assert_eq!(violations[0].op, "capture");
            assert_eq!(violations[0].message, "$.data: 違う");
        }
        for kind in ["caller_input", "unknown_op"] {
            // 進行役の呼び方の誤りは、試験の誤り。製品の呼び方の誤りは、製品の誤り。
            let (violations, problems) = with(3, kind);
            assert_eq!((violations.len(), problems.len()), (0, 1), "{kind}");
            let (violations, problems) = with(2, kind);
            assert_eq!((violations.len(), problems.len()), (1, 0), "{kind}");
        }
    }

    #[test]
    fn calls_of_the_products_are_compared_by_number() {
        let trace = |plan: &Plan| {
            let (left, did) = left();
            left.trace(plan, &did, &mut Leveler::new(""))
        };
        let mut plan = plan();
        let first = trace(&plan);
        assert_eq!(first["others"], json!({"kbp capture 0": 1}));
        assert_eq!(first["calls"][0]["label"], "1回目");
        assert_eq!(first["calls"].as_array().unwrap().len(), 1);
        plan.varies.push(Varies {
            product: "kbp",
            op: "capture",
            reason: "定期の問い合わせ",
        });
        assert_eq!(trace(&plan)["others"], json!({}));
    }

    /// 流れの途中では書きかけを読まず、終わった後の書きかけは誤りにする。
    #[test]
    fn half_written_rows_are_not_swallowed_at_the_end() {
        let name = format!("igk-calls-{}", std::process::id());
        let place = std::env::temp_dir().join(name);
        let records = place.join("records");
        fs::create_dir_all(&records).unwrap();
        assert!(rows(&records).unwrap().is_empty());
        fs::write(records.join("calls.jsonl"), "{\"call\":1}\n{\"ca").unwrap();
        assert_eq!(rows(&records).unwrap(), [json!({"call": 1})]);
        assert!(Left::read(&place).is_err());
        fs::remove_dir_all(&place).unwrap();
    }
}
