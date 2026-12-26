//! 台本の印。流れの途中で決まる値を、台本の行に入れる（[`crate::trial::Trial::mark`]）。
//!
//! 印は、`<止めるWMH>` のように書いた、台本の行の中の文字列。値の全体が印のものだけを替える。

use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value;

use crate::plan::Plan;

/// 印を1回替えたこと。
#[derive(Debug, Clone, Serialize)]
pub struct Marked {
    pub mark: String,
    /// 入れた値。`None` は、印に戻した。
    pub value: Option<String>,
    /// 替える直前の呼び出しの番号と、進行役の最後の呼び出しの名前。
    pub after: (u64, String),
}

/// 台本の行の中の印。
fn marks(row: &Value) -> BTreeSet<&str> {
    match row {
        Value::String(text) if text.starts_with('<') && text.ends_with('>') => [&**text].into(),
        Value::Array(items) => items.iter().flat_map(marks).collect(),
        Value::Object(map) => map.values().flat_map(marks).collect(),
        _ => BTreeSet::new(),
    }
}

/// 呼び出し `call` の時の値。替えていないか、印に戻してあれば `None`。
fn at<'m>(mark: &str, done: &'m [Marked], call: u64) -> Option<&'m str> {
    let mut done = done.iter().rev().filter(|one| one.after.0 < call);
    done.find(|one| one.mark == mark)?.value.as_deref()
}

/// 印を、今の値に替えた台本。
pub fn fill(script: &Value, done: &[Marked]) -> Value {
    let each = |(key, item): (&String, &Value)| (key.clone(), fill(item, done));
    match script {
        Value::String(text) => at(text, done, u64::MAX).unwrap_or(text).into(),
        Value::Array(items) => items.iter().map(|item| fill(item, done)).collect(),
        Value::Object(map) => Value::Object(map.iter().map(each).collect()),
        other => other.clone(),
    }
}

/// 印の使い方の誤り。`rows` は、中継役の記録の行。
///
/// 守りを外した流れだけの印も、手順は同じなので、守りありの流れで替えてよい。
pub fn mistakes(plan: &Plan, guarded: bool, done: &[Marked], rows: &[Value]) -> Vec<String> {
    let all = plan.faults.iter().chain(&plan.unguarded.faults);
    let known: BTreeSet<&str> = all.flat_map(|fault| marks(&fault.row)).collect();
    let missing = done.iter().filter(|one| !known.contains(&*one.mark));
    let mut found: Vec<String> = missing
        .map(|one| format!("替えた印「{}」が、台本にない", one.mark))
        .collect();
    let faults = plan.faults(guarded);
    for row in rows.iter().filter(|row| row["event"] == "start") {
        let call = row["call"].as_u64().unwrap_or_default();
        let used = faults.iter().filter(|fault| row["fault"] == fault.name());
        let left = used.flat_map(|fault| marks(&fault.row));
        let left = left.filter(|mark| at(mark, done, call).is_none());
        found.extend(left.map(|mark| {
            format!("印「{mark}」を値に替えないまま、台本の行が、呼び出し{call}で使われた")
        }));
    }
    found
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn marked(mark: &str, value: Option<&str>, after: u64) -> Marked {
        let (mark, value) = (mark.to_owned(), value.map(str::to_owned));
        let after = (after, String::new());
        Marked { mark, value, after }
    }

    #[test]
    fn only_whole_values_are_filled_and_can_be_put_back() {
        let script = |a: &str, b: &str| json!([{"contains": a, "env": {"X": b}, "n": "a<a>"}]);
        let mut done = vec![marked("<a>", Some("一"), 1), marked("<b>", Some("二"), 1)];
        assert_eq!(fill(&script("<a>", "<b>"), &done), script("一", "二"));
        done.push(marked("<a>", None, 2));
        assert_eq!(fill(&script("<a>", "<b>"), &done), script("<a>", "二"));
    }

    /// 印のまま使われた行と、台本にない印は、試験の誤りになる。
    #[test]
    fn unfilled_and_unknown_marks_are_mistakes() {
        let scenarios = crate::outage::all();
        let plan = &scenarios[0].plan;
        let mark = "<止めるWMH>";
        let rows = [json!({"event": "start", "call": 5, "fault": "WMHを止める"})];
        let told = |done: &[Marked]| mistakes(plan, true, done, &rows);
        assert!(told(&[marked(mark, Some("x"), 4)]).is_empty());
        // 替えていない。後から替えた。使われる前に戻した。
        let back = [marked(mark, Some("x"), 2), marked(mark, None, 4)];
        for done in [&[][..], &[marked(mark, Some("x"), 5)], &back] {
            assert!(told(done)[0].contains("値に替えないまま"), "{done:?}");
        }
        // 守りを外した流れだけの印は、守りありの流れで替えてもよい。
        let done = ["<替える担当>", "<ない印>"].map(|name| marked(name, Some("x"), 1));
        assert_eq!(
            mistakes(plan, true, &done, &[]),
            ["替えた印「<ない印>」が、台本にない"]
        );
    }
}
