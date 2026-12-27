//! 進行役が、中継役を通さずに行ったこと（`records/desk.jsonl`）。起こした失敗の確かめ方、2回の比べ方と、
//! 鍵が残っていないことの見方。

use std::env::consts::EXE_SUFFIX;
use std::rc::Rc;

use serde_json::{Value, json};

use crate::http::Secret;
use crate::late::drop_late;
use crate::place::Place;
use crate::plan::{Fault, Plan};
use crate::same::Leveler;
use crate::settings::files;

/// 残してはいけない値と、代わりに書く印。
pub type Secrets = [(Rc<Secret>, &'static str)];

fn row<'r>(rows: &'r [Value], label: &str) -> Option<&'r Value> {
    rows.iter().find(|row| row["label"] == *label)
}

/// 進行役が起こす失敗が、書いた呼び出しで起きたか。
pub fn mistakes(plan: &Plan, guarded: bool, rows: &[Value]) -> Vec<String> {
    let mut found = Vec::new();
    for fault in plan.faults(guarded).into_iter().filter(|f| f.by_runner()) {
        let name = fault.name();
        for label in &fault.at {
            let row = row(rows, label).filter(|row| row["fault"] == *name);
            let Some(row) = row else {
                found.push(format!("台本の行「{name}」が、「{label}」で起きていない"));
                continue;
            };
            // 断られた返事を捨てても、「保存の後」を試したことにならない。
            if row["dropped"] == true && row["status"] != 200 {
                let status = &row["status"];
                found.push(format!(
                    "「{label}」の返事を捨てたが、成功していない（{status}）"
                ));
            }
        }
    }
    found
}

/// 2回流した結果を比べるための記録。`hurried` なら、混み具合で付くものを、番号を付ける前に外す。
pub fn trace(rows: &[Value], leveler: &mut Leveler, hurried: bool) -> Value {
    let mut rows = rows.to_vec();
    if hurried {
        rows.iter_mut().for_each(drop_late);
    }
    rows.iter().for_each(|row| leveler.find(row));
    rows.iter().map(|row| leveler.value(row)).collect()
}

/// 進行役が守りを外すなら、その呼び出しの前までに行ったこと。まだ進んでいなければ `None`。
pub fn start<'r>(plan: &Plan, rows: &'r [Value]) -> Option<&'r [Value]> {
    let faults: Vec<&Fault> = plan.unguarded.faults.iter().collect();
    let guard = |row: &Value| {
        let label = row["label"].as_str().unwrap_or_default();
        faults.iter().any(|fault| fault.at.contains(&label))
    };
    Some(&rows[..rows.iter().position(guard)?])
}

pub fn hidden(text: &str, secrets: &Secrets) -> String {
    let hide = |text: String, (secret, mark): &(Rc<Secret>, &str)| secret.hide(&text, mark);
    secrets.iter().fold(text.to_owned(), hide)
}

/// 値の中の鍵を、印に替える。あったかを返す。
pub fn hide(value: &mut Value, secrets: &Secrets) -> bool {
    let text = value.to_string();
    let clean = hidden(&text, secrets);
    let found = clean != text;
    if found {
        // 鍵に、JSONで書き方の変わる字はない（`Secret::new`）。
        *value = serde_json::from_str(&clean).unwrap_or(json!("<読めなくなった値>"));
    }
    found
}

/// 場所に残るファイルのうち、鍵か符号が入ったもの。読めないものがあれば、「ない」と言えないので誤り。
pub fn leaks(place: &Place, secrets: &Secrets) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    // 製品と中継役の実行ファイルは、流す前からあり、変わらない。
    let ours = |name: &&String| !name.starts_with("real/") && !name.ends_with(EXE_SUFFIX);
    let names = files(&place.dir)?;
    for name in names.iter().filter(|n| EXE_SUFFIX.is_empty() || ours(n)) {
        let text = place.read_file(&place.dir.join(name))?;
        if secrets.iter().any(|(secret, _)| secret.is_in(&text)) {
            found.push(name.clone());
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Unguarded;

    const KEY: &str = "kakuu-no-kagi-0123456789";

    fn plan() -> Plan {
        let row = |name: &str, act: &str| json!({"name": name, "product": "desk", "do": act});
        Plan {
            id: "S7-x",
            rules: vec!["IGK-3"],
            title: "",
            uses: vec!["acz"],
            faults: vec![Fault {
                at: vec!["1回目"],
                row: row("捨てる", "drop_reply"),
            }],
            checks: vec!["数"],
            unguarded: Unguarded::new("")
                .fault(&["送り直し"], row("替える", "new_op"))
                .falls("数", 2),
            allows: Vec::new(),
            varies: Vec::new(),
        }
    }

    #[test]
    fn a_fault_of_the_runner_must_happen_where_it_was_written() {
        let plan = plan();
        assert!(plan.mistakes().is_empty(), "{:?}", plan.mistakes());
        let first = json!({"label": "1回目", "status": 200, "fault": "捨てる", "dropped": true});
        let again = json!({"label": "送り直し", "status": 200, "fault": "替える"});
        let rows = [json!({"label": "用意"}), first, again];
        let none: Vec<String> = Vec::new();
        assert_eq!(mistakes(&plan, true, &rows), none);
        assert_eq!(mistakes(&plan, false, &rows), none);
        assert_eq!(start(&plan, &rows).unwrap().len(), 2);
        assert!(start(&plan, &rows[..2]).is_none());
        assert!(mistakes(&plan, false, &rows[..2])[0].contains("「送り直し」で起きていない"));
        let mut refused = rows.clone();
        refused[1]["status"] = json!(409);
        assert!(mistakes(&plan, true, &refused)[0].contains("成功していない"));
        // 知らない失敗と、ACZを使わない形は、流す前に断る。ACZとほかの製品を使う形は、書ける。
        let mut unknown = self::plan();
        unknown.faults[0].row["do"] = json!("delay");
        let mut without = self::plan();
        without.uses = vec!["wmh"];
        assert!(!unknown.mistakes().is_empty() && !without.mistakes().is_empty());
        let mut mixed = self::plan();
        mixed.uses.push("wmh");
        assert!(mixed.mistakes().is_empty(), "{:?}", mixed.mistakes());
    }

    /// 鍵は、ファイルの中でも値の中でも見つけ、見つけたことだけを言う。
    #[test]
    fn a_key_left_behind_is_found() {
        let dir = std::env::temp_dir().join(format!("igk-told-{}", std::process::id()));
        for name in ["real/acz", "work"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        let place = Place { dir: dir.clone() };
        let secrets = [(Rc::new(Secret::new(KEY).unwrap()), "<鍵>")];
        let write = |name: &str| std::fs::write(dir.join(name), format!("\0{KEY}\n")).unwrap();
        std::fs::write(dir.join("work/b"), "ほかのもの").unwrap();
        assert_eq!(leaks(&place, &secrets), Ok(vec![]));
        write("real/acz/x");
        write("work/a");
        assert_eq!(leaks(&place, &secrets), Ok(vec!["work/a".to_owned()]));
        std::fs::remove_dir_all(dir).unwrap();
        let mut value = json!({"a": [format!("Bearer {KEY}")]});
        assert!(hide(&mut value, &secrets) && !hide(&mut value, &secrets));
        assert_eq!(value, json!({"a": ["Bearer <鍵>"]}));
    }
}
