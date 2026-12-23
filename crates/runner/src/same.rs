//! 2回流した結果を比べる前に、毎回変わるものをそろえる。
//!
//! そろえるのは、ID、時刻、場所のフォルダだけ。件数、版、状態は、そのまま比べる。

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::Value;

static MOVING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\b(?P<id>[0-7][0-9A-HJKMNP-TV-Z]{25})\b",
        r"|\b\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z",
    ))
    .expect("決まった正規表現")
});

/// 1回の流れに、1つ使う。同じIDは同じ番号になるので、取り違えは残る。
pub struct Leveler {
    place: Vec<String>,
    ids: BTreeMap<String, usize>,
}

impl Leveler {
    pub fn new(place: &str) -> Leveler {
        let place = vec![place.to_owned(), place.replace('\\', "/")];
        Leveler {
            place: place.into_iter().filter(|p| !p.is_empty()).collect(),
            ids: BTreeMap::new(),
        }
    }

    pub fn text(&mut self, text: &str) -> String {
        let mut text = text.to_owned();
        for place in &self.place {
            text = text.replace(place, "<場所>");
        }
        let ids = &mut self.ids;
        let level = |found: &Captures| match found.name("id") {
            Some(id) => {
                let next = ids.len() + 1;
                let number = ids.entry(id.as_str().to_owned()).or_insert(next);
                format!("<ID{number}>")
            }
            None => "<時刻>".to_owned(),
        };
        MOVING.replace_all(&text, level).into_owned()
    }

    pub fn value(&mut self, value: &Value) -> Value {
        match value {
            // 返事は、JSONの文字列として記録に入っている。
            Value::String(text) => match serde_json::from_str::<Value>(text) {
                Ok(inner @ (Value::Object(_) | Value::Array(_))) => self.value(&inner),
                _ => Value::String(self.text(text)),
            },
            Value::Array(items) => items.iter().map(|item| self.value(item)).collect(),
            Value::Object(map) => map
                .iter()
                .map(|(key, item)| (self.text(key), self.value(item)))
                .collect(),
            other => other.clone(),
        }
    }
}

/// 初めに違う所。同じなら `None`。
pub fn difference(a: &Value, b: &Value) -> Option<String> {
    fn walk(at: String, a: &Value, b: &Value) -> Option<String> {
        match (a, b) {
            (Value::Object(x), Value::Object(y)) if x.keys().eq(y.keys()) => x
                .iter()
                .find_map(|(key, item)| walk(format!("{at}.{key}"), item, &y[key])),
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x
                .iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (x, y))| walk(format!("{at}[{i}]"), x, y)),
            _ => (a != b).then(|| format!("{at}: {a} と {b}")),
        }
    }
    walk("$".to_owned(), a, b)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const A: &str = "01QAP8QZ005JY9NP39HYAA8SAG";
    const B: &str = "01QAP8QZ005JY9NP39HYAA8SAH";

    fn level(value: &Value) -> Value {
        Leveler::new(r"C:\t\one").value(value)
    }

    #[test]
    fn only_ids_times_and_the_place_are_leveled() {
        let row = json!({
            "stdout": format!(r#"{{"ref":"kbp:entry/{A}@2","op":"{B}","rev":17,"at":"2030-04-01T10:34:00.000Z"}}"#),
            "args": [r"C:\t\one\turn\a.json", "C:/t/one/turn/a.json", A],
        });
        assert_eq!(
            level(&row),
            json!({
                "args": [r"<場所>\turn\a.json", "<場所>/turn/a.json", "<ID1>"],
                "stdout": {"at": "<時刻>", "op": "<ID2>", "ref": "kbp:entry/<ID1>@2", "rev": 17},
            })
        );
    }

    /// IDをすべて同じ印にすると、別の対象を指す誤りが見えなくなる。
    #[test]
    fn a_swapped_id_is_still_a_difference() {
        let (same, swapped) = (level(&json!([A, B, A])), level(&json!([A, B, B])));
        assert_eq!(level(&json!([B, A, B])), same);
        assert_eq!(difference(&same, &same), None);
        assert_eq!(
            difference(&same, &swapped).unwrap(),
            r#"$[2]: "<ID1>" と "<ID2>""#
        );
        assert!(difference(&json!({"n": 1}), &json!({"n": 1, "m": 1})).is_some());
        assert!(difference(&json!([1]), &json!([1, 1])).is_some());
    }
}
