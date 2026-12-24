//! WMHに残ったもの。`changes` と `history` の両方で数え、中身は `show` で読む。
//!
//! 両方から漏れた記録は、見つけられない。`export` ができたら、KBPと同じように書き出しから数える。

use std::collections::BTreeMap;

use serde_json::Value;

use crate::actor::{Person, in_order, list};
use crate::trial::{Call, Step};

/// 起きたこと。1つの操作が、いくつも残すことがある。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Event {
    /// 対象の参照。版は除く。
    pub on: String,
    /// `created`、`run`、`acceptance` など。
    pub kind: String,
    pub op: String,
}

/// 位置を控えてから、今までに残ったもの。
pub struct Log {
    /// 中身を読んだ呼び出し。
    pub call: Call,
    pub events: Vec<Event>,
    /// 対象ごとの、`show` の項目。
    pub things: BTreeMap<String, Value>,
}

/// 版を除いた参照。
pub fn bare(entry: &str) -> &str {
    entry.split('@').next().unwrap_or(entry)
}

/// `wmh:run/…` の `run`。
pub fn kind(entry: &str) -> &str {
    let name = entry.split(':').nth(1).unwrap_or(entry);
    name.split('/').next().unwrap_or(name)
}

impl Person<'_> {
    /// 今の位置。ここから後の変化を、[`Person::log`] で読む。
    pub fn position(&self, label: &str) -> Step<String> {
        let reply = self.ask("wmh", label, &["changes"]).run()?.whole()?;
        let position = reply["data"]["position"].as_str();
        let position = position.ok_or_else(|| format!("位置を取れない: {reply}"))?;
        Ok(position.to_owned())
    }

    /// `since` の後に残ったもの。`changes` と `history` が食い違えば、数えられないので誤りにする。
    pub fn log(&self, label: &str, since: &str) -> Step<Log> {
        let (mut events, mut at) = (Vec::new(), since.to_owned());
        for page in 1.. {
            let label = format!("{label}（changes{page}）");
            let call = self.ask("wmh", &label, &["changes", "--after", &at]);
            let reply = call.run()?.succeeded()?.reply()?;
            events.extend(events_of(&reply["data"]["items"])?);
            let next = reply["data"]["position"].as_str().unwrap_or_default();
            if reply["more"]["withheld"] != 0 {
                return Err(format!("変化の全部を示していない: {reply}"));
            }
            if reply["more"]["limited"] == 0 {
                break;
            }
            if next.is_empty() || next == at {
                return Err(format!("変化の続きを読めない: {reply}"));
            }
            at = next.to_owned();
        }

        let mut asked: Vec<&String> = Vec::new();
        for event in &events {
            if !asked.contains(&&event.on) {
                asked.push(&event.on);
            }
        }
        for (index, entry) in asked.iter().enumerate() {
            let label = format!("{label}（history{}）", index + 1);
            let call = self.ask("wmh", &label, &["history", entry]);
            let reply = call.run()?.whole()?;
            agree(entry, &events, &events_of(&reply["data"]["events"])?)?;
        }

        if asked.len() > 50 {
            return Err("対象が多すぎて、一度に開けない".into());
        }
        let refs = asked.iter().map(|entry| entry.as_str());
        let words: Vec<&str> = ["show"].into_iter().chain(refs).collect();
        let call = self.ask("wmh", &format!("{label}（show）"), &words).run()?;
        let items = in_order(&call.whole()?["data"]["items"], &asked)?;
        let things: BTreeMap<String, Value> = asked.into_iter().cloned().zip(items).collect();
        whole(&things)?;
        Ok(Log {
            call,
            events,
            things,
        })
    }
}

fn events_of(items: &Value) -> Step<Vec<Event>> {
    let read = |item: &Value| {
        let text = |key: &str| item[key].as_str().map(str::to_owned);
        Some(Event {
            on: bare(item["ref"].as_str()?).to_owned(),
            kind: text("type")?,
            op: text("op")?,
        })
    };
    let events: Option<Vec<Event>> = list(items).map(read).collect();
    events
        .filter(|_| items.is_array())
        .ok_or_else(|| format!("変化を読めない: {items}"))
}

/// 1つの対象について、`changes` と `history` に、同じことが同じ数だけあるか。
fn agree(entry: &str, changes: &[Event], history: &[Event]) -> Step<()> {
    let of = |events: &[Event]| {
        let mut mine: Vec<Event> = events.iter().filter(|e| e.on == entry).cloned().collect();
        mine.sort();
        mine
    };
    let (changes, history) = (of(changes), of(history));
    if changes == history {
        return Ok(());
    }
    Err(format!(
        "{entry} の changes と history が食い違う: {changes:?} と {history:?}"
    ))
}

/// 開けた対象が指す先も、すべて `changes` に出ているか。
fn whole(things: &BTreeMap<String, Value>) -> Step<()> {
    for (entry, item) in things {
        if item["status"] != "ok" {
            return Err(format!("残ったものを開けない: {item}"));
        }
        let detail = &item["detail"];
        let one = ["task", "run", "report", "report_in_review"].map(|key| &detail[key]);
        let named = one.into_iter().chain(list(&detail["runs"]));
        for name in named.chain([&detail["acceptance"]["report"]]) {
            if let Some(name) = name.as_str().filter(|n| !things.contains_key(bare(n))) {
                return Err(format!("{entry} が指す {name} が、changes にない"));
            }
        }
    }
    Ok(())
}

/// 数えるもの。用意したもの（`prepared`）は、受け入れたことだけを数える。
///
/// 二重を見逃さないように、同じものが2回あれば、2つ返す。
pub fn counted(events: &[Event], prepared: &[String]) -> Vec<(String, String)> {
    let counts = |event: &&Event| match event.kind.as_str() {
        "acceptance" => true,
        "created" | "run" => !prepared.contains(&event.on),
        _ => false,
    };
    let found = events.iter().filter(counts);
    found.map(|e| (e.on.clone(), e.kind.clone())).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn event(on: &str, kind: &str, op: &str) -> Event {
        let [on, kind, op] = [on, kind, op].map(str::to_owned);
        Event { on, kind, op }
    }

    /// 受入が二重に残れば、同じ報告、同じ操作IDでも、2つと数える。
    #[test]
    fn a_double_is_counted_twice() {
        let prepared = ["wmh:report/A".to_owned(), "wmh:run/A".to_owned()];
        let mut events = vec![
            event("wmh:report/A", "created", "1"),
            event("wmh:run/A", "run", "1"),
            event("wmh:task/A", "state", "2"),
            event("wmh:report/A", "acceptance", "2"),
        ];
        let once = ("wmh:report/A".to_owned(), "acceptance".to_owned());
        assert_eq!(counted(&events, &prepared), std::slice::from_ref(&once));
        events.push(event("wmh:report/A", "acceptance", "2"));
        assert_eq!(counted(&events, &prepared), [once.clone(), once]);
        // 用意していないものは、種類によらず数える。
        events.push(event("wmh:artifact/B", "created", "3"));
        assert_eq!(counted(&events, &prepared).len(), 3);
        assert_eq!(counted(&events, &[]).len(), 5);
    }

    #[test]
    fn changes_and_history_must_say_the_same() {
        let one = event("wmh:report/A", "acceptance", "2");
        let other = event("wmh:task/B", "created", "3");
        let changes = [one.clone(), other];
        let check = |history: &[Event]| agree("wmh:report/A", &changes, history);
        assert!(check(std::slice::from_ref(&one)).is_ok());
        // どちらかに漏れるか、数か操作IDが違う。
        assert!(check(&[]).is_err());
        assert!(check(&[one.clone(), one]).is_err());
        assert!(check(&[event("wmh:report/A", "acceptance", "9")]).is_err());
        let extra = event("wmh:report/A", "created", "1");
        assert!(agree("wmh:report/A", &[], &[extra]).is_err());
    }

    #[test]
    fn everything_pointed_at_must_be_known() {
        let mut things = BTreeMap::new();
        let item = |detail: Value| json!({"status": "ok", "detail": detail});
        things.insert("wmh:task/A".into(), item(json!({"runs": ["wmh:run/A"]})));
        assert!(whole(&things).unwrap_err().contains("wmh:run/A"));
        let run = item(json!({"task": "wmh:task/A@1", "report": null}));
        things.insert("wmh:run/A".into(), run);
        assert_eq!(whole(&things), Ok(()));
        things.insert("wmh:task/B".into(), json!({"status": "not_found"}));
        assert!(whole(&things).is_err());
        assert!(events_of(&json!([{"ref": "wmh:run/A", "type": "run"}])).is_err());
        assert!(events_of(&Value::Null).is_err());
    }
}
