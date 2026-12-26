//! 返事の中の、件の値より厳しい目印を探す（IGK-4、約束の4章「読む相手が `index` のとき」）。WMHとKBPの
//! シナリオで、同じものを使う。
//!
//! 目印は、送れないものの題や文に入れる文字列と、送れないものの参照。件は、`ref` を持ち、行の並びを
//! 持たないオブジェクト。値（`ai`、`external`）のない件は、`ref` の指す対象の値で決める。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

const PROVIDERS: [&str; 3] = ["claude", "codex", "agy"];
const EXTERNAL: [&str; 3] = ["none", "limited", "public"];

/// 送れないプロバイダと、`external` の段。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Limit {
    deny: BTreeSet<String>,
    external: usize,
}

impl Limit {
    pub fn new(deny: &[&str], external: &str) -> Limit {
        let deny = deny.iter().map(|one| (*one).to_owned()).collect();
        let external = EXTERNAL.iter().position(|one| *one == external);
        Limit {
            deny,
            external: external.unwrap_or_default(),
        }
    }

    /// `ai` を持つ件の値。持たなければ `None`。
    pub fn of(item: &Value) -> Option<Limit> {
        let ai = item.get("ai")?.as_object()?;
        let denied = |name: &&str| {
            let except = ai.get("except").and_then(|except| except.get(*name));
            except
                .or_else(|| ai.get("all"))
                .is_none_or(|word| word != "allow")
        };
        let deny: Vec<&str> = PROVIDERS.into_iter().filter(denied).collect();
        let external = item["external"].as_str().unwrap_or("none");
        Some(Limit::new(&deny, external))
    }

    /// 2つを合わせた、厳しい方。
    pub(crate) fn strictest(&self, other: &Limit) -> Limit {
        Limit {
            deny: self.deny.union(&other.deny).cloned().collect(),
            external: self.external.min(other.external),
        }
    }

    /// この値のものが、`item` の値の件に入っていてはいけないか。
    fn stricter_than(&self, item: &Limit) -> bool {
        !self.deny.is_subset(&item.deny) || self.external < item.external
    }
}

/// 参照の、対象を表す部分。版と箇所を除く。
fn object(on: &str) -> &str {
    let on = on.split('#').next().unwrap_or(on);
    match on.strip_prefix("git:") {
        Some(_) => on,
        None => {
            let id = on.rsplit('/').next().unwrap_or(on);
            id.split('@').next().unwrap_or(id)
        }
    }
}

/// 入れた目印。
#[derive(Default)]
pub struct Planted {
    words: BTreeMap<String, Limit>,
    /// 対象を表す部分ごとの、名前と値。
    refs: BTreeMap<String, (String, Limit)>,
}

/// 件の名前ごとの、入っていてはいけない目印の名前。
pub type Found = BTreeMap<String, BTreeSet<String>>;

impl Planted {
    pub fn word(&mut self, word: &str, limit: Limit) {
        self.words.insert(word.to_owned(), limit);
    }

    pub fn refer(&mut self, name: &str, on: &str, limit: Limit) {
        let row = (name.to_owned(), limit);
        self.refs.insert(object(on).to_owned(), row);
    }

    /// 入れたときの名前。入れていない参照は、そのまま。
    pub fn name(&self, on: &str) -> String {
        let known = self.refs.get(object(on));
        known.map_or_else(|| on.to_owned(), |(name, _)| name.clone())
    }

    /// 送れないものの目印のうち、`told` のどこにもないもの。
    pub fn missing(&self, told: &str) -> Vec<String> {
        let hidden = |limit: &Limit| *limit != Limit::default();
        let words = self.words.iter().filter(|(_, limit)| hidden(limit));
        let words = words.map(|(word, _)| (word, word));
        let refs = self.refs.iter().filter(|(_, (_, limit))| hidden(limit));
        let refs = refs.map(|(on, (name, _))| (on, name));
        let gone = words.chain(refs).filter(|(on, _)| !told.contains(*on));
        gone.map(|(_, name)| name.clone()).collect()
    }

    /// `reply` の件ごとの、件の値より厳しい目印。件の外は、誰にでも送れる値で見て、名前を「件の外」に
    /// する。`asked` は、呼ぶ側が渡した参照。
    pub fn leaks(&self, reply: &Value, asked: &[&str]) -> Found {
        let mut found = Found::new();
        let rest = self.strip(reply, asked, &mut found);
        self.look("件の外", &rest, &Limit::default(), asked, &mut found);
        found
    }

    /// 目印の語で探したときに、その語より緩い値の件が当たれば、隠れた文に当たったことになる。
    pub fn hit(&self, word: &str, reply: &Value) -> Found {
        let mut found = Found::new();
        let data = &reply["data"];
        let rows = data["items"].as_array().or(data["results"].as_array());
        for item in rows.into_iter().flatten() {
            let value = Limit::of(item).unwrap_or_default();
            let mark = self.words.get(word);
            if mark.is_some_and(|mark| mark.stricter_than(&value)) {
                let name = self.name(item["ref"].as_str().unwrap_or_default());
                found.entry(name).or_default().insert(word.to_owned());
            }
        }
        found
    }

    /// 件を調べながら取り除き、残りを返す。
    fn strip(&self, node: &Value, asked: &[&str], found: &mut Found) -> Value {
        match node {
            Value::Array(items) => {
                let items = items.iter().map(|item| self.strip(item, asked, found));
                items.collect()
            }
            Value::Object(map) => {
                let lists = ["items", "events", "results"];
                let item = node["ref"].as_str();
                match item.filter(|_| !lists.iter().any(|key| map.contains_key(*key))) {
                    Some(on) => {
                        self.item(on, node, asked, found);
                        Value::Null
                    }
                    None => {
                        // `words` は、探した語の控え。
                        let kept = map.iter().filter(|(key, _)| *key != "words");
                        let kept: Map<String, Value> = kept
                            .map(|(key, one)| (key.clone(), self.strip(one, asked, found)))
                            .collect();
                        kept.into()
                    }
                }
            }
            other => other.clone(),
        }
    }

    fn item(&self, on: &str, item: &Value, asked: &[&str], found: &mut Found) {
        let known = self.refs.get(object(on));
        let value = Limit::of(item).or_else(|| known.map(|(_, limit)| limit.clone()));
        // 持ち主の参照（報告の作業と実行、実行の作業）は、残してよい（約束の4章）。
        let owners: &[&str] = match on.split('/').next() {
            Some("wmh:report") => &["task", "run"],
            Some("wmh:run") => &["task"],
            _ => &[],
        };
        let owners = owners
            .iter()
            .filter_map(|key| item["detail"][*key].as_str());
        let passed: Vec<&str> = owners.chain([on]).chain(asked.iter().copied()).collect();
        let value = value.unwrap_or_default();
        self.look(&self.name(on), item, &value, &passed, found);
    }

    fn look(&self, name: &str, node: &Value, value: &Limit, passed: &[&str], found: &mut Found) {
        let text = node.to_string();
        let words = self
            .words
            .iter()
            .filter(|(_, limit)| limit.stricter_than(value));
        let words = words.filter(|(word, _)| text.contains(*word));
        let refs = self.refs.iter().filter(|(on, (_, limit))| {
            let mine = passed.iter().any(|one| object(one) == *on);
            !mine && limit.stricter_than(value) && text.contains(*on)
        });
        let marks = words.map(|(word, _)| word);
        let marks: Vec<&String> = marks.chain(refs.map(|(_, (name, _))| name)).collect();
        if !marks.is_empty() {
            let row = found.entry(name.to_owned()).or_default();
            row.extend(marks.into_iter().cloned());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn planted() -> Planted {
        let mut planted = Planted::default();
        let codex = || Limit::new(&["codex"], "none");
        planted.word("MKsecret", codex());
        planted.refer("封", "wmh:doc/01S@1", codex());
        planted.refer("開", "wmh:doc/01O", Limit::default());
        planted.refer("報", "wmh:report/01R", Limit::default());
        planted
    }

    fn told(reply: Value, asked: &[&str]) -> Value {
        json!(planted().leaks(&reply, asked))
    }

    #[test]
    fn marks_stricter_than_the_item_are_found() {
        let open = json!({"all": "allow", "except": {}});
        let sealed = json!({"all": "allow", "except": {"codex": "deny"}});
        let item = |ai: &Value, external: &str| {
            json!({"data": {"items": [{"ref": "wmh:doc/01O", "ai": ai, "external": external,
                   "title": "MKsecret", "to": "wmh:doc/01S@2#line=1"}]}})
        };
        let both = json!({"開": ["MKsecret", "封"]});
        assert_eq!(told(item(&open, "none"), &[]), both);
        // 件が同じだけ厳しければ、入っていてよい。`external` が緩ければ、いけない。
        assert_eq!(told(item(&sealed, "none"), &[]), json!({}));
        assert_eq!(told(item(&sealed, "public"), &[]), both);
        assert_eq!(told(item(&json!({"all": "deny"}), "none"), &[]), json!({}));
        // 渡した参照は、数えない。
        let asked = told(item(&open, "none"), &["wmh:doc/01S"]);
        assert_eq!(asked, json!({"開": ["MKsecret"]}));
    }

    #[test]
    fn items_without_values_owners_and_the_outside() {
        // 値のない件は、対象の値。行の並びを持つものは、件ではない。
        let row = json!({"data": {"ref": "wmh:doc/01O", "events": [
            {"ref": "wmh:doc/01S", "title": "MKsecret"}, {"ref": "wmh:doc/01O", "to": "MKsecret"}]}});
        assert_eq!(told(row, &[]), json!({"開": ["MKsecret"]}));
        let report = json!({"ref": "wmh:report/01R", "detail": {"task": "wmh:doc/01S@1"}});
        assert_eq!(told(report, &[]), json!({}));
        let outside = json!({"data": {"words": ["MKsecret"]}, "error": {"message": "MKsecret"}});
        assert_eq!(told(outside, &[]), json!({"件の外": ["MKsecret"]}));
    }

    #[test]
    fn unused_marks_are_reported_as_missing() {
        assert_eq!(
            planted().missing("MKsecret wmh:doc/01S"),
            Vec::<String>::new()
        );
        assert_eq!(planted().missing("wmh:doc/01O"), ["MKsecret", "封"]);
    }
}
