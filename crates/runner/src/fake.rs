//! ACZの偽のプロバイダ。台本を置き、記録を読む（ACZの `crates/fake-provider/README.md`）。

use std::fs;

use serde_json::{Value, json};

use crate::actor::list;
use crate::place::Place;
use crate::settings::files;
use crate::trial::Step;

/// ACZの設定に書く名前と、代わりに動かす実行ファイル。1つでも欠ければ、本物が動き得る。
pub const FAKES: [(&str, &str); 3] = [
    ("claude", "fake-claude"),
    ("codex", "fake-codex"),
    ("agy", "fake-acp"),
];

const SCRIPT: &str = "fake-cli.jsonl";

/// 台本を、作業フォルダ `work/<folder>` に置く。
pub fn script(place: &Place, folder: &str, lines: &[Value]) -> Step<()> {
    let folder = place.work().join(folder);
    let text: Vec<String> = lines.iter().map(Value::to_string).collect();
    fs::create_dir_all(&folder)
        .and_then(|()| fs::write(folder.join(SCRIPT), text.join("\n")))
        .map_err(|e| format!("偽のプロバイダの台本を置けない: {e}"))
}

/// すぐ後に `run` がある `ask` を発言に替え、尋ねずに動かす台本にする。替えたかを返す。
///
/// 消すだけでは、`run` が、その前にある別の `ask` の実行とみなされることがある。
pub fn skip_ask(lines: &mut [Value]) -> bool {
    let mut found = false;
    for at in 1..lines.len() {
        if lines[at]["do"] == "run" && lines[at - 1]["do"] == "ask" {
            lines[at - 1] = json!({"do": "say", "text": "尋ねずに動かします"});
            found = true;
        }
    }
    found
}

/// 起動ごとの記録。まだ起動していなければ、空。
fn launches(place: &Place, folder: &str) -> Step<Vec<Vec<Value>>> {
    let folder = place.work().join(folder).join(format!("{SCRIPT}.records"));
    let mut found: Vec<(String, Vec<Value>)> = Vec::new();
    if !folder.exists() {
        return Ok(Vec::new());
    }
    // 書きかけのものは、名前が `.tmp` で終わる。
    for name in files(&folder)?.iter().filter(|n| n.ends_with(".json")) {
        let Some((launch, _)) = name.split_once('/') else {
            continue;
        };
        let row = serde_json::from_slice(&place.read_file(&folder.join(name))?);
        let row = row.map_err(|e| format!("偽のプロバイダの記録を読めない（{name}）: {e}"))?;
        match found.last_mut().filter(|(last, _)| last == launch) {
            Some((_, rows)) => rows.push(row),
            None => found.push((launch.to_owned(), vec![row])),
        }
    }
    Ok(found.into_iter().map(|(_, rows)| rows).collect())
}

/// 届いた入力の文。起動ごとに、届いた順で並べる。
pub fn inputs(place: &Place, folder: &str) -> Step<Value> {
    let launches = launches(place, folder)?;
    let texts = |rows: &Vec<Value>| -> Vec<Value> { rows.iter().filter_map(input).collect() };
    Ok(launches.iter().map(texts).collect())
}

/// 偽のプロバイダが、実際に動かしたコマンドの数。
pub fn ran(place: &Place, folder: &str) -> Step<usize> {
    let launches = launches(place, folder)?;
    let rows = launches.iter().flatten();
    Ok(rows.filter(|row| row["kind"] == "command").count())
}

/// 標準入力の1行が利用者の入力なら、その文。書き方は、プロバイダごとに違う。
fn input(row: &Value) -> Option<Value> {
    let line = &row["line"];
    let parts = match (line["type"].as_str(), line["method"].as_str()) {
        _ if row["kind"] != "stdin" => return None,
        (Some("user"), _) => &line["message"]["content"],
        (_, Some("turn/start" | "turn/steer")) => &line["params"]["input"],
        (_, Some("session/prompt")) => &line["params"]["prompt"],
        _ => return None,
    };
    if parts.is_string() {
        return Some(parts.clone());
    }
    let parts: Vec<&str> = list(parts)
        .filter_map(|part| part["text"].as_str())
        .collect();
    Some(json!(parts.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_ask_before_a_run_is_skipped() {
        let line = |act: &str| json!({ "do": act });
        let mut lines = ["ask", "ask", "run", "ask"].map(line);
        assert!(skip_ask(&mut lines));
        let acts = lines.each_ref().map(|line| line["do"].as_str().unwrap());
        assert_eq!(acts, ["ask", "say", "run", "ask"]);
        assert!(!skip_ask(&mut [line("ask"), line("say"), line("run")]));
    }

    /// 3種の入力を起動ごとに読み、書きかけと、ほかの行は数えない。
    #[test]
    fn what_reached_each_provider_is_read() {
        let name = format!("igk-fake-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let place = Place { dir: dir.clone() };
        script(&place, "a", &[json!({"do": "ack"}), json!({"do": "hold"})]).unwrap();
        assert_eq!(inputs(&place, "a"), Ok(json!([])));
        let write = |name: &str, row: Value| {
            let path = dir.join("work/a/fake-cli.jsonl.records").join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, row.to_string()).unwrap();
        };
        let stdin = |line: Value| json!({"kind": "stdin", "line": line});
        let user = |text: &str| stdin(json!({"type": "user", "message": {"content": text}}));
        write("launch-001/000001.json", json!({"kind": "start"}));
        write("launch-001/000002.json", user("一"));
        write("launch-001/000003.json", user("二"));
        write("launch-001/000004.tmp", user("書きかけ"));
        write(
            "launch-002/000001.json",
            stdin(json!({"type": "control_request"})),
        );
        let text = json!([{"type": "text", "text": "三"}]);
        let codex = json!({"method": "turn/start", "params": {"input": text}});
        write("launch-003/000001.json", stdin(codex));
        let agy = json!({"method": "session/prompt", "params": {"prompt": text}});
        write("launch-004/000001.json", stdin(agy));
        write("launch-004/000002.json", json!({"kind": "command"}));
        write("session-x.json", user("起動の外"));
        let expected = json!([["一", "二"], [], ["三"], ["三"]]);
        assert_eq!(inputs(&place, "a"), Ok(expected));
        assert_eq!(ran(&place, "a"), Ok(1));
        fs::remove_dir_all(dir).unwrap();
    }
}
