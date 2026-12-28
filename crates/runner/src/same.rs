//! 2回流した結果を比べる前に、毎回変わるものをそろえる。
//!
//! そろえるのは、ID、時刻、場所のフォルダと、進行役が確かめた値（[`Leveler::learn`]）だけ。
//! 文の中の日時や、JSONに見える文、件数、版、状態は、そのまま比べる。

use std::cmp::Reverse;
use std::sync::LazyLock;

use regex::{NoExpand, Regex};
use serde_json::{Number, Value, json};

/// 値の全体が、IDか参照か、変化の位置（`<ID>:<番号>`）のもの。
static ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[a-z]+:[a-z_]+/)?([0-7][0-9A-HJKMNP-TV-Z]{25})(?:@\d+|:\d+)?(?:#.*)?$")
        .expect("決まった正規表現")
});
/// 値の全体が、時刻のもの。
static TIME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z$").expect("決まった正規表現")
});

/// `stale_source` と `product_mismatch` の文にある、確かめた時刻。ちょうど1つでなければ、どれか
/// 分からないので `None`。
pub fn checked_at(warning: &Value) -> Option<&str> {
    static AT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z").expect("決まった正規表現")
    });
    let code = warning["code"].as_str()?;
    let text = warning["message"].as_str();
    let text = text.filter(|_| ["stale_source", "product_mismatch"].contains(&code))?;
    let mut found = AT.find_iter(text);
    let at = found.next()?.as_str();
    found.next().is_none().then_some(at)
}

/// 1回の流れに、1つ使う。同じIDは同じ番号になるので、取り違えは残る。
#[derive(Clone)]
pub struct Leveler {
    place: Option<Regex>,
    /// 毎回変わってよいと、進行役が知っている値。
    moving: Vec<String>,
    /// 値として出たIDと、出てきた `moving`。番号は、初めて出た順。文の中では、ここにあるもの
    /// だけをそろえる。
    ids: Vec<String>,
}

impl Leveler {
    pub fn new(place: &str) -> Leveler {
        // 区切りは、`/` と `\` が混ざることがある。
        let parts: Vec<String> = place.split(['/', '\\']).map(regex::escape).collect();
        let place = (!place.is_empty()).then(|| Regex::new(&parts.join(r"[\\/]+")));
        Leveler {
            place: place.and_then(Result::ok),
            moving: Vec::new(),
            ids: Vec::new(),
        }
    }

    pub fn learn(&mut self, value: &str) {
        self.moving.push(value.to_owned());
    }

    /// 値として出たIDを覚える。そろえる前に、比べるもの全部に使う。
    pub fn find(&mut self, value: &Value) {
        match value {
            // 全体が時刻の値は `<時刻>` になるので、番号を取らない。取ると、知らせの文の時刻を覚えた
            // 流れだけ、後のIDの番号がずれる。
            Value::String(text) if !TIME.is_match(text) => {
                let id = ID.captures(text).and_then(|found| found.get(1));
                let moving = self.moving.iter().filter(|value| text.contains(*value));
                for value in id
                    .map(|id| id.as_str())
                    .into_iter()
                    .chain(moving.map(String::as_str))
                {
                    if !self.ids.iter().any(|known| known == value) {
                        self.ids.push(value.to_owned());
                    }
                }
            }
            Value::Array(items) => items.iter().for_each(|item| self.find(item)),
            Value::Object(map) => map.values().for_each(|item| self.find(item)),
            Value::Number(n) if self.moves(n) => self.find(&json!(n.to_string())),
            _ => {}
        }
    }

    pub fn text(&self, text: &str) -> String {
        if TIME.is_match(text) {
            return "<時刻>".to_owned();
        }
        let mut text = match &self.place {
            Some(place) => place.replace_all(text, NoExpand("<場所>")).into_owned(),
            None => text.to_owned(),
        };
        // 長い方から替える。値の中に、別のIDが入っていることがある。
        let mut ids: Vec<(usize, &String)> = self.ids.iter().enumerate().collect();
        ids.sort_by_key(|(_, id)| Reverse(id.len()));
        for (index, id) in ids {
            text = text.replace(id, &format!("<ID{}>", index + 1));
        }
        text
    }

    /// 進行役が知っている、毎回変わってよい番号。
    fn moves(&self, number: &Number) -> bool {
        self.moving.contains(&number.to_string())
    }

    pub fn value(&self, value: &Value) -> Value {
        match value {
            Value::String(text) => Value::String(self.text(text)),
            Value::Array(items) => items.iter().map(|item| self.value(item)).collect(),
            Value::Object(map) => map
                .iter()
                .map(|(key, item)| (self.text(key), self.value(item)))
                .collect(),
            Value::Number(n) if self.moves(n) => Value::String(self.text(&n.to_string())),
            other => other.clone(),
        }
    }
}

/// 記録では文字列になっている、返事と入力を読み解く。JSONでなければ、そのまま。
pub fn decoded(value: &Value) -> Value {
    let parsed = value.as_str().map(serde_json::from_str::<Value>);
    match parsed {
        Some(Ok(inner)) => inner,
        _ => value.clone(),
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
        let mut leveler = Leveler::new(r"C:\t\one");
        leveler.find(value);
        leveler.value(value)
    }

    #[test]
    fn a_learned_time_standing_alone_takes_no_number() {
        let at = "2030-04-01T10:34:00.000Z";
        let row = json!([at, A, format!("{at} に確かめた")]);
        let mut leveler = Leveler::new("");
        leveler.learn(at);
        leveler.find(&row);
        let expected = json!(["<時刻>", "<ID1>", "<ID2> に確かめた"]);
        assert_eq!(leveler.value(&row), expected);
    }

    #[test]
    fn only_ids_times_and_the_place_are_leveled() {
        let row = json!({
            "a": {"ref": format!("kbp:entry/{A}@2"), "rev": 17, "at": "2030-04-01T10:34:00.000Z"},
            "position": format!("{A}:34"),
            "paths": [r"C:\t\one\turn\a.json", "C:/t/one/turn", r"C:/t\one", format!("投入{A}です")],
            // 毎回変わってよいと分からないもの。
            "text": ["[1, 2]", "期限 2030-04-01T10:34:00.000Z", format!("投入{B}です")],
        });
        assert_eq!(
            level(&row),
            json!({
                "a": {"ref": "kbp:entry/<ID1>@2", "rev": 17, "at": "<時刻>"},
                "position": "<ID1>:34",
                "paths": [r"<場所>\turn\a.json", "<場所>/turn", "<場所>", "投入<ID1>です"],
                "text": ["[1, 2]", "期限 2030-04-01T10:34:00.000Z", format!("投入{B}です")],
            })
        );
    }

    /// ほかの知らせの時刻や、2つある時刻は、そろえない。
    #[test]
    fn only_the_time_the_actor_was_checked_is_picked() {
        let at = "2030-04-01T10:20:00.000Z";
        let pick = |code, text| checked_at(&json!({"code": code, "message": text})).is_some();
        assert!(pick("stale_source", format!("{at} に確かめた")));
        assert!(pick("product_mismatch", format!("{at} に確かめた")));
        assert!(!pick("other", format!("{at} に確かめた")));
        assert!(!pick("stale_source", format!("{at} と {at}")));
    }

    /// 番号は、覚えたものだけを、数でも文の中でもそろえる。
    #[test]
    fn only_learned_numbers_are_leveled() {
        let mut leveler = Leveler::new("");
        leveler.learn("3001");
        let row = |a, b| json!([a, 3002, 3, b, "第3002版"]);
        let found = row(json!(3001), "第3001版");
        leveler.find(&found);
        assert_eq!(leveler.value(&found), row(json!("<ID1>"), "第<ID1>版"));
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
