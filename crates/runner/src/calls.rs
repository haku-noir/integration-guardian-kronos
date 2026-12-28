//! 中継役の記録を読み、製品の違反と、試験の側の誤りに分ける。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::late::drop_late;
use crate::plan::{BY_PRODUCT, Plan, Varies};
use crate::same::{Leveler, decoded};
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
    /// 読めなかったもの。
    pub broken: Vec<String>,
}

/// 進行役がしたこと。
#[derive(Default)]
pub struct Did {
    /// 進行役の呼び出しの番号と名前。ここにない番号は、製品が自分から行った呼び出し。
    pub labels: BTreeMap<u64, String>,
    /// 進行役が止めたので、終わりの行がなくてよい呼び出し。
    pub killed: BTreeSet<u64>,
    /// `killed` のうち、`gate` の行で待ち始めたのを見てから落とした呼び出し。
    pub held: BTreeSet<u64>,
}

impl Did {
    fn label(&self, call: u64) -> &str {
        self.labels.get(&call).map_or(BY_PRODUCT, |label| label)
    }
}

/// 流れの途中で読む、記録の行。今書いている途中の行は、除く。
pub fn rows(records: &Path) -> Result<Vec<Value>, String> {
    let text = read(&records.join("calls.jsonl"))?;
    let ended = text.iter().rposition(|&b| b == b'\n').unwrap_or(0);
    let mut broken = Vec::new();
    let rows = parse(&text[..ended], &mut broken);
    broken.pop().map_or(Ok(rows), Err)
}

/// 読めない行は `broken` に残し、読めた行だけを返す。
fn parse(text: &[u8], broken: &mut Vec<String>) -> Vec<Value> {
    let lines = text.split(|&b| b == b'\n').filter(|line| !line.is_empty());
    let parsed = lines.map(serde_json::from_slice);
    let mut failed = |e| broken.push(format!("中継役の記録に、読めない行がある: {e}"));
    parsed
        .filter_map(|row: Result<Value, _>| row.map_err(&mut failed).ok())
        .collect()
}

/// なければ空。
fn read(path: &Path) -> Result<Vec<u8>, String> {
    match fs::read(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        read => read.map_err(|e| format!("中継役の記録を読めない: {e}")),
    }
}

impl Left {
    /// すべてのプロセスが止まってから読む。一部が読めなくても、読めた分は使う。
    pub fn read(place: &Path) -> Left {
        let mut broken = Vec::new();
        let mut get = |name: &str| {
            let failed = |message| broken.push(message);
            read(&place.join(name)).map_err(failed).unwrap_or_default()
        };
        let rows = get("records/calls.jsonl");
        let counts = get("records/faults-state.json");
        let errors = get("relay/relay-errors.jsonl");
        let rows = parse(&rows, &mut broken);
        let counts = parse(&counts, &mut broken).pop().unwrap_or_default();
        Left {
            rows,
            counts: counts.as_object().cloned().unwrap_or_default(),
            errors: parse(&errors, &mut broken),
            broken,
        }
    }

    fn with_event(&self, event: &str) -> impl Iterator<Item = (u64, &Value)> {
        let rows = self.rows.iter().filter(move |row| row["event"] == event);
        rows.map(|row| (row["call"].as_u64().unwrap_or_default(), row))
    }

    /// 製品の違反と、試験の側の誤り。
    pub fn examine(&self, plan: &Plan, guarded: bool, did: &Did) -> (Vec<Violation>, Vec<String>) {
        let (mut violations, mut problems) = (Vec::new(), self.broken.clone());
        let ends: BTreeMap<u64, &Value> = self.with_event("end").collect();
        let starts: BTreeMap<u64, &Value> = self.with_event("start").collect();
        for (call, start) in &starts {
            let cut = !did.labels.contains_key(call) && varying(plan, start, &Value::Null);
            if !ends.contains_key(call) && !did.killed.contains(call) && !cut {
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
                // 約束にない操作は、シナリオに書いた呼び出しのものだけを、違反として渡し、件数を後で見る。
                let known = (did.label(*call), product, "unknown_op");
                let known = kind == known.2
                    && (plan.allows.iter()).any(|a| (a.at, a.product, a.kind) == known);
                if matches!(kind, "caller_input" | "unknown_op") && !known {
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
                    label: did.label(*call).to_owned(),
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
        let mut faults = plan.faults(guarded);
        faults.retain(|fault| !fault.by_runner());
        let mut hits: BTreeSet<(&str, &str)> = BTreeSet::new();
        for (call, start) in self.with_event("start") {
            let Some(name) = start["fault"].as_str() else {
                continue;
            };
            let label = did.label(call);
            let expected = faults.iter().find(|f| f.name() == name);
            if !expected.is_some_and(|f| f.at.contains(&label)) {
                problems.push(format!(
                    "台本の行「{name}」が、書いていない呼び出し{call}（{label}）で起きた"
                ));
            }
        }
        // 始まりの行の `fault` は、選んだ印。起きたかは、終わりの行で分かる。
        for (call, end) in ends {
            if let Some(name) = end["fault"].as_str() {
                hits.insert((name, did.label(*call)));
            }
        }
        // `delay` の行で待っている間に製品が打ち切った呼び出しと、`gate` の行で待たせたまま進行役が落とした
        // 呼び出し。終わりの行がなく、中継役の数にも入らないが、待たせたことは起きている。
        let mut cut: BTreeMap<&str, u64> = BTreeMap::new();
        for (call, start) in self.with_event("start") {
            let unended = !did.labels.contains_key(&call) && !ends.contains_key(&call);
            let name = start["fault"].as_str().filter(|_| unended);
            let does = |name: &str, act: &str| {
                let mut rows = faults.iter().filter(|f| f.name() == name);
                rows.any(|f| f.row["do"] == act)
            };
            let cut_off = |name: &&str| {
                (does(name, "delay") && varying(plan, start, &Value::Null))
                    || (does(name, "gate") && did.held.contains(&call))
            };
            if let Some(name) = name.filter(cut_off) {
                hits.insert((name, did.label(call)));
                *cut.entry(name).or_default() += 1;
            }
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
            let happened = applied + cut.get(name).copied().unwrap_or(0);
            if happened < times.unwrap_or(1) || (times.is_some() && missed > 0) {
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

    /// 2回流した結果を比べるための記録。`calls` は進行役の呼び出し、`others` は製品が自分から
    /// 行った呼び出し。`others` は、順番が変わり得るので、中身の順に並べる。
    pub fn trace(&self, plan: &Plan, did: &Did, leveler: &mut Leveler) -> Value {
        let ends: BTreeMap<u64, &Value> = self.with_event("end").collect();
        let (mut calls, mut others) = (Vec::new(), Vec::new());
        // ACZが待ちきれずに打ち切る場所では、KBPが相手を待ちきれないことも、混み具合で変わる。
        let hurried = plan.hurried();
        for (call, start) in self.with_event("start") {
            let end = ends.get(&call).copied().unwrap_or(&Value::Null);
            let mut row = json!({"label": did.label(call)});
            for key in ["product", "args", "env", "input", "fault"] {
                row[key] = decoded_at(key, &start[key]);
            }
            let outcome = ["exit", "stdout", "stderr", "sent", "called"];
            for key in outcome
                .into_iter()
                .chain(["stdin", "ai_added", "ai_recreated"])
            {
                row[key] = decoded_at(key, &end[key]);
            }
            unnumber(&mut row, call);
            if hurried {
                drop_late(&mut row);
            }
            // 控えのファイルの名前には、作った時刻の分と、同じ分の中の番号が入る。
            // 台本の行を使うと、呼ぶ側に渡した返事も、`sent` に残る。
            for reply in ["/stdout", "/sent/stdout"] {
                for at in ["/data/backup/place", "/data/previous_place"] {
                    let place = row.pointer_mut(&format!("{reply}{at}"));
                    if let Some(place) = place.filter(|place| place.is_string()) {
                        *place = json!("<控えの場所>");
                    }
                }
                let warnings = row.pointer_mut(&format!("{reply}/warnings"));
                if let Some(warnings) = warnings.and_then(Value::as_array_mut).filter(|_| hurried) {
                    warnings.retain(|warning| warning["code"] != "stale_source");
                }
                // 動いているACZは、つないだ製品の様子などを自分でも書くので、行の数が毎回変わり得る。
                let backup = row.pointer_mut(&format!("{reply}/data/backup"));
                let counted =
                    |one: &&mut Value| start["product"] == "acz" && one["objects"].is_u64();
                if let Some(backup) = backup.filter(counted) {
                    backup["objects"] = json!("<行の数>");
                }
                // 戻しの前のプロセス番号は、別のプロセスに使い回されると、生きていると数えられる。
                let left = row.pointer_mut(&format!("{reply}/data/processes_left"));
                if let Some(left) = left.filter(|_| start["product"] == "acz") {
                    *left = json!("<残ったプロセス>");
                }
                // 書き出しには、控えの名前が入る。照合値と同じく、大きさも毎回変わる。
                let data = row.pointer_mut(&format!("{reply}/data"));
                if let Some(data) = data.filter(|data| data["sha256"].is_string()) {
                    data["bytes"] = json!("<書き出しの大きさ>");
                }
            }
            if did.labels.contains_key(&call) {
                calls.push(row);
                continue;
            }
            if !varying(plan, start, end) {
                others.push(row);
            }
        }
        calls.iter().for_each(|row| leveler.find(row));
        let calls: Vec<Value> = calls.iter().map(|row| leveler.value(row)).collect();
        // 順番が決まらないので、ここで初めて出るIDの番号は、呼び出しごとに付ける。
        let level = |row: &Value| {
            let mut own = leveler.clone();
            own.find(row);
            own.value(row)
        };
        let mut others: Vec<Value> = others.iter().map(level).collect();
        others.sort_by_cached_key(Value::to_string);
        json!({"calls": calls, "others": others})
    }

    /// 守りを外す呼び出しが始まるまでの記録。
    pub fn start(&self, plan: &Plan, did: &Did, mut leveler: Leveler) -> Option<Value> {
        let faults = &plan.unguarded.faults;
        let guard = |label: &String| faults.iter().any(|f| f.at.contains(&label.as_str()));
        let first = did.labels.iter().find(|(_, label)| guard(label))?.0;
        let at = |row: &Value| row["event"] == "start" && row["call"] == *first;
        let before = Left {
            rows: self.rows[..self.rows.iter().position(at)?].to_vec(),
            ..Left::default()
        };
        Some(before.trace(plan, did, &mut leveler))
    }
}

/// 中継役が替えた入力を置くファイルの名前から、呼び出しの通し番号を外す。製品が自分から出す
/// 呼び出しの回数が変わると、番号も変わる。
fn unnumber(row: &mut Value, call: u64) {
    let Some(args) = row
        .pointer_mut("/called/args")
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    let numbered = format!("-{call}.json");
    for arg in args {
        let path = arg.as_str().filter(|path| path.contains("inputs"));
        if let Some(head) = path.and_then(|path| path.strip_suffix(&numbered)) {
            *arg = json!(format!("{head}.json"));
        }
    }
}

/// 回数が変わってよいと書いた呼び出しか。打ち切られて終わりの記録がないものは、引数の初めの語で、
/// 操作を見分ける。
fn varying(plan: &Plan, start: &Value, end: &Value) -> bool {
    let matches = |v: &Varies| {
        let begins = || {
            let mut words = v.op.split(' ').enumerate();
            words.all(|(index, word)| start["args"][index] == word)
        };
        let same = end["check"]["op"]
            .as_str()
            .map_or_else(begins, |op| v.op == op);
        let args = start["args"].as_array().map_or(&[][..], Vec::as_slice);
        let reads = |pair: &[Value]| {
            let value = pair[1].as_str().unwrap_or_default();
            pair[0] == "--for" && value.starts_with(v.reader)
        };
        start["product"] == v.product && same && (v.reader.is_empty() || args.windows(2).any(reads))
    };
    plan.varies.iter().any(matches)
}

/// 記録の欄のうち、JSONが文字列で入っている所だけを読み解く。題や本文は、文のまま比べる。
fn decoded_at(key: &str, value: &Value) -> Value {
    match (key, value) {
        ("stdout" | "input" | "stdin", _) => decoded(value),
        ("ai_added", Value::Array(lines)) => lines.iter().map(decoded).collect(),
        ("sent" | "called", Value::Object(map)) => map
            .iter()
            .map(|(key, item)| (key.clone(), decoded_at(key, item)))
            .collect(),
        _ => value.clone(),
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{Allowed, Fault, Unguarded, Varies};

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
            ..Left::default()
        };
        let did = Did {
            labels: [(1, "1回目".to_owned())].into(),
            ..Did::default()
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
        // 選ばれたが、その呼び出しでは空振りした。
        is_problem("「1回目」で起きていない", |left, _| {
            left.rows[3]["fault"] = Value::Null;
            left.rows[3]["missed"] = json!("捨てる");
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

    /// `gate` で待たせたまま進行役が落とした呼び出しは、終わりの行がなくても、起きたと数える。待ち始めを
    /// 見ていなければ、数えない。
    #[test]
    fn a_call_held_at_a_gate_and_killed_happened() {
        let problems = |held: bool| {
            let mut plan = plan();
            let row = json!({"name": "待たせる", "product": "kbp", "do": "gate"});
            plan.faults.push(Fault {
                at: vec![BY_PRODUCT],
                row,
            });
            let (mut left, mut did) = left();
            // 製品からの呼び出し2が、待たせたまま終わらなくなった。
            left.rows
                .retain(|row| row["event"] == "start" || row["call"] != 2);
            left.rows[1]["fault"] = json!("待たせる");
            let count = json!({"applied": 0, "missed": 0, "times": 1});
            left.counts.insert("待たせる".into(), count);
            did.killed.insert(2);
            if held {
                did.held.insert(2);
            }
            left.examine(&plan, true, &did).1.len()
        };
        assert_eq!((problems(true), problems(false)), (0, 2));
    }

    /// 製品が待ちきれずに打ち切った `delay` は、中継役の数に入らなくても、起きたと数える。
    #[test]
    fn a_delay_cut_by_the_product_happened() {
        let problems = |act: &str, varies: bool| {
            let mut plan = plan();
            let row = json!({"name": "待たせる", "product": "kbp", "do": act});
            plan.faults.push(Fault {
                at: vec![BY_PRODUCT],
                row,
            });
            if varies {
                plan.varies.push(Varies {
                    product: "kbp",
                    op: "capture",
                    reader: "",
                    reason: "打ち切る",
                });
            }
            let (mut left, did) = left();
            left.rows[1]["fault"] = json!("待たせる");
            left.rows.remove(2);
            let count = json!({"applied": 0, "missed": 0, "times": "all"});
            left.counts.insert("待たせる".into(), count);
            let (_, problems) = left.examine(&plan, true, &did);
            problems.iter().filter(|p| p.contains("待たせる")).count()
        };
        // 打ち切ってよいと書いていない呼び出しと、待たせるのでない行は、起きていないまま。
        let found = [("delay", true), ("delay", false), ("refuse", true)];
        assert_eq!(found.map(|(act, varies)| problems(act, varies)), [0, 2, 2]);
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
        // 約束にない操作は、シナリオに書いた呼び出しのものだけを、許すかを後で見る違反にする。
        let mut plan = plan();
        plan.allows.push(Allowed {
            at: "1回目",
            count: 1,
            product: "kbp",
            op: "",
            kind: "unknown_op",
            reason: "KBPだけの操作",
        });
        let (own, input) = ("unknown_op", "caller_input");
        for (label, kind, expected) in [("1回目", own, 1), ("用意", own, 0), ("1回目", input, 0)]
        {
            let (mut left, mut did) = left();
            did.labels.insert(1, label.to_owned());
            left.rows[3]["check"]["violations"] = json!([{"kind": kind}]);
            assert_eq!(
                left.examine(&plan, true, &did).0.len(),
                expected,
                "{label} {kind}"
            );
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
    fn calls_of_the_products_are_compared_by_content() {
        let trace = |plan: &Plan| {
            let (left, did) = left();
            left.trace(plan, &did, &mut Leveler::new(""))
        };
        let mut plan = plan();
        let first = trace(&plan);
        assert_eq!(first["calls"].as_array().unwrap().len(), 1);
        assert_eq!(first["calls"][0]["label"], "1回目");
        assert_eq!(first["others"][0]["args"], json!(["capture"]));
        plan.varies.push(Varies {
            product: "kbp",
            op: "capture",
            reader: "",
            reason: "定期の問い合わせ",
        });
        assert_eq!(trace(&plan)["others"], json!([]));
        // `--for` の値で絞ると、`--for` のないエージェントの呼び出しは、比べたまま。
        plan.varies[0].reader = "index";
        assert_eq!(trace(&plan)["others"], first["others"]);
    }

    /// 相手を待ちきれなかった知らせは、ACZが打ち切る場所だけで、比べない。ほかの知らせは残す。
    #[test]
    fn late_answers_are_not_compared_only_where_acz_hurries() {
        let codes = |plan: &Plan| {
            let (mut left, did) = left();
            let warnings = json!([{"code": "stale_source"}, {"code": "no_words"}]);
            for row in left.rows.iter_mut().filter(|row| row["event"] == "end") {
                row["stdout"] = json!(json!({ "warnings": warnings }).to_string());
            }
            let found = left.trace(plan, &did, &mut Leveler::new(""));
            let warnings = &found["others"][0]["stdout"]["warnings"];
            let codes = warnings.as_array().unwrap().iter();
            codes.map(|one| one["code"].clone()).collect::<Vec<_>>()
        };
        let mut plan = plan();
        plan.varies.push(Varies {
            product: "wmh",
            op: "changes",
            reader: "index",
            reason: "定期の問い合わせ",
        });
        assert_eq!(codes(&plan), ["stale_source", "no_words"]);
        plan.uses.push("acz");
        assert_eq!(codes(&plan), ["no_words"]);
    }

    /// 打ち切られて終わりの記録がないのは、回数が変わると書いた、製品からの呼び出しだけが許される。
    #[test]
    fn only_the_calls_written_as_varying_may_be_cut() {
        let cut = |args: [&str; 2], at: usize| {
            let mut plan = plan();
            plan.varies.push(Varies {
                product: "kbp",
                op: "task check",
                reader: "",
                reason: "打ち切る",
            });
            let (mut left, did) = left();
            left.rows[at]["args"] = json!(args);
            left.rows
                .retain(|row| row["event"] == "start" || row["call"] != at + 1);
            let (_, problems) = left.examine(&plan, true, &did);
            let open = problems
                .iter()
                .any(|p| p.contains("終わりまで記録されていない"));
            (
                open,
                left.trace(&plan, &did, &mut Leveler::new(""))["others"].clone(),
            )
        };
        assert_eq!(cut(["task", "check"], 1), (false, json!([])));
        assert!(cut(["task", "take"], 1).0);
        // 進行役の呼び出しは、打ち切られない。
        assert!(cut(["task", "check"], 0).0);
    }

    /// 替えた入力のファイルは、呼び出しの通し番号が違っても、同じとみなす。
    #[test]
    fn the_call_number_of_a_rewritten_input_is_not_compared() {
        let trace = |path: &str| {
            let (mut left, did) = left();
            left.rows[3]["called"] = json!({"args": ["--input", path]});
            left.trace(&plan(), &did, &mut Leveler::new(""))
        };
        assert_eq!(
            trace(r"records\inputs\f-1.json"),
            trace(r"records\inputs\f.json")
        );
        assert_ne!(
            trace(r"records\inputs\f-2.json"),
            trace(r"records\inputs\f-1.json")
        );
        assert_ne!(trace("turn/f-1.json"), trace("turn/f.json"));
    }

    /// 控えの場所は、返事の決まった項目だけをそろえる。文の中に出たものは、そのまま比べる。
    #[test]
    fn only_the_places_of_backups_are_leveled() {
        let trace = |stdout: Value| {
            let (mut left, did) = left();
            left.rows[3]["stdout"] = json!(stdout.to_string());
            left.rows[3]["sent"] = json!({"stdout": stdout.to_string()});
            left.trace(&plan(), &did, &mut Leveler::new(""))
        };
        let reply = |at: &str| json!({"data": {"backup": {"place": at}, "previous_place": at}});
        assert_eq!(trace(reply("b-1")), trace(reply("b-2")));
        let text = |at: &str| json!({"data": {"place": at}, "warnings": [at]});
        assert_ne!(trace(text("b-1")), trace(text("b-2")));
        // 大きさをそろえるのは、照合値のある書き出しだけ。
        let written = |bytes: u64| json!({"data": {"sha256": "ab", "bytes": bytes}});
        assert_eq!(trace(written(7866)), trace(written(7864)));
        let shown = |bytes: u64| json!({"data": {"bytes": bytes}});
        assert_ne!(trace(shown(7866)), trace(shown(7864)));
    }

    /// 守りを外す前に、製品が自分から行った呼び出しも、比べるものに入る。
    #[test]
    fn the_start_ends_where_the_guard_is_removed() {
        let start = |change: fn(&mut Did)| {
            let (left, mut did) = left();
            change(&mut did);
            left.start(&plan(), &did, Leveler::new(""))
        };
        assert_eq!(start(|_| {}), None);
        let found = start(|did| did.labels = [(2, "2回目".to_owned())].into()).unwrap();
        assert_eq!(found["others"][0]["fault"], "捨てる");
        assert_eq!(found["calls"], json!([]));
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
        // 回数の控えも壊れているが、読めた行は残す。
        fs::write(records.join("faults-state.json"), "{").unwrap();
        let left = Left::read(&place);
        assert_eq!((left.rows.len(), left.broken.len()), (1, 2));
        fs::remove_dir_all(&place).unwrap();
    }
}
