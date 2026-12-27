//! ACZの偽のプロバイダ。台本を置き、記録を読む（ACZの `crates/fake-provider/README.md`）。

use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use serde_json::{Value, json};

use crate::actor::list;
use crate::place::Place;
use crate::same::decoded;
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
    let line = |line: &Value| {
        let mut line = line.clone();
        // 守りを避けるときの書き方は、偽のプロバイダには見せない。
        line.as_object_mut().map(|line| line.remove("around"));
        line.to_string()
    };
    let text: Vec<String> = lines.iter().map(line).collect();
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

/// 初めの `hold` を `complete` に替え、応答を終わらせる台本にする。替えたかを返す。
pub fn finish(lines: &mut [Value]) -> bool {
    let hold = lines.iter_mut().find(|line| line["do"] == "hold");
    hold.map(|line| *line = json!({"do": "complete"})).is_some()
}

/// すぐ後に `exit` がある、初めの `await_input` を、受け取ったことも出さない形にする。替えたかを返す。
pub fn say_nothing(lines: &mut [Value]) -> bool {
    let ends = |two: &[Value]| two[0]["do"] == "await_input" && two[1]["do"] == "exit";
    let at = lines.windows(2).position(ends);
    at.map(|at| lines[at]["silent"] = json!(true)).is_some()
}

/// `around` のある `run` を、そちらを動かす台本にする。替えたかを返す。
pub fn go_around(lines: &mut [Value]) -> bool {
    let mut found = false;
    for line in lines.iter_mut().filter(|line| line["do"] == "run") {
        if line["around"].is_array() {
            line["argv"] = line["around"].clone();
            found = true;
        }
    }
    found
}

/// 台本の `hold` まで進み、止まっているか。
pub fn holds(place: &Place, folder: &str) -> Step<bool> {
    let launches = launches(place, folder)?;
    let mut rows = launches.iter().flatten();
    Ok(rows.any(|row| row["kind"] == "reach" && row["action"]["do"] == "hold"))
}

/// 応答をやめるように、求められたか（Claude）。
pub fn interrupted(place: &Place, folder: &str) -> Step<bool> {
    let launches = launches(place, folder)?;
    let mut rows = launches.iter().flatten();
    Ok(rows.any(|row| row["line"]["request"]["subtype"] == "interrupt"))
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

/// プロバイダと、プロバイダ側の会話の番号ごとの、作業フォルダ。
type Sessions = BTreeMap<(String, String), BTreeSet<String>>;

/// 偽のプロバイダが開いた会話の番号。毎回変わる。
pub fn sessions(place: &Place) -> Step<Sessions> {
    let failed = |e: std::io::Error| format!("作業フォルダを読めない: {e}");
    let mut users = Sessions::new();
    for folder in fs::read_dir(place.work()).map_err(failed)? {
        let folder = folder.map_err(failed)?.file_name();
        let folder = folder.to_string_lossy().into_owned();
        for rows in launches(place, &folder)? {
            let of = |kind: &str, key: &str| {
                let row = rows.iter().find(|row| row["kind"] == *kind)?;
                row[key].as_str().map(str::to_owned)
            };
            if let Some(one) = of("start", "provider").zip(of("session", "id")) {
                users.entry(one).or_default().insert(folder.clone());
            }
        }
    }
    Ok(users)
}

/// 別の作業フォルダの会話で重なった、プロバイダ側の会話の番号。
///
/// 重なると、ACZが自分の守りで応答を中断する。本物では起きないので、製品について何も言えない。
pub fn clashes(sessions: &Sessions) -> Vec<String> {
    let shared = sessions.iter().filter(|(_, folders)| folders.len() > 1);
    let told = shared.map(|((provider, id), folders)| {
        let folders: Vec<&str> = folders.iter().map(String::as_str).collect();
        let folders = folders.join("、");
        format!("偽のプロバイダの会話の番号が重なった: {provider} の {id}（{folders}）")
    });
    told.collect()
}

/// 届いた入力の文。起動ごとに、届いた順で並べる。
pub fn inputs(place: &Place, folder: &str) -> Step<Value> {
    let launches = launches(place, folder)?;
    let texts = |rows: &Vec<Value>| -> Vec<Value> { rows.iter().filter_map(input).collect() };
    Ok(launches.iter().map(texts).collect())
}

/// 届いた入力の文を、プロバイダごとに、届いた順で並べる。
pub fn by_provider(place: &Place, folder: &str) -> Step<Value> {
    let mut found: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for rows in launches(place, folder)? {
        let provider = rows.iter().find(|row| row["kind"] == "start");
        if let Some(provider) = provider.and_then(|row| row["provider"].as_str()) {
            let texts = rows.iter().filter_map(input);
            found.entry(provider.to_owned()).or_default().extend(texts);
        }
    }
    Ok(json!(found))
}

/// 動かしたコマンドの、引数、終了コード、JSONの答え。起動の順で、動かした順。
pub fn commands(place: &Place, folder: &str) -> Step<Value> {
    let launches = launches(place, folder)?;
    let rows = launches.iter().flatten();
    let commands = rows.filter(|row| row["kind"] == "command");
    let command = |row: &Value| {
        let reply = decoded(&row["stdout"]);
        json!({"argv": row["argv"], "code": row["code"], "reply": reply})
    };
    Ok(commands.map(command).collect())
}

/// 目印（「目印」と続く1字）を、プロバイダごとに探す。`received` は、標準入力の全部の行と起動の引数など、
/// `read` は、動かしたコマンドの答えから。入力の文のほか、指示に入った分も見落とさない。
pub fn marks(place: &Place, folder: &str) -> Step<Value> {
    let mut found: [BTreeMap<String, BTreeSet<String>>; 2] = Default::default();
    for rows in launches(place, folder)? {
        let start = rows.iter().find(|row| row["kind"] == "start");
        let Some(provider) = start.and_then(|row| row["provider"].as_str()) else {
            continue;
        };
        for row in &rows {
            let (of, text) = match row["kind"].as_str() {
                Some("stdin" | "start") => (0, row.to_string()),
                Some("command") => (1, row["stdout"].to_string()),
                _ => continue,
            };
            let after = text.split("目印").skip(1);
            let marks = after.filter_map(|rest| rest.chars().next().map(String::from));
            found[of]
                .entry(provider.to_owned())
                .or_default()
                .extend(marks);
        }
    }
    let [received, read] = found;
    Ok(json!({"received": received, "read": read}))
}

/// Codexの許可の問い合わせに、ACZが返したもの。起動の順で、返した順。
pub fn decisions(place: &Place, folder: &str) -> Step<Value> {
    let launches = launches(place, folder)?;
    let results = launches.iter().flatten().filter_map(|row| {
        let result = &row["line"]["result"];
        result["decision"].is_string().then(|| result.clone())
    });
    Ok(results.collect())
}

/// `words` のうち、エージェントに届いたもの（起動の引数、標準入力の行、動かしたコマンドの出力）にあるもの。
pub fn mentioned<'w>(place: &Place, folder: &str, words: &[&'w str]) -> Step<Vec<&'w str>> {
    let launches = launches(place, folder)?;
    let received = launches
        .iter()
        .flatten()
        .filter_map(|row| match row["kind"].as_str() {
            Some("stdin" | "start") => Some(row.to_string()),
            Some("command") => Some(row["stdout"].to_string()),
            _ => None,
        });
    let received: Vec<String> = received.collect();
    let found = |word: &&str| received.iter().any(|text| text.contains(*word));
    Ok(words.iter().copied().filter(found).collect())
}

/// 依頼や返信を囲む、終わりの印の番号。書いた側が知り得ないように、毎回変わる。
pub fn end_marks(value: &Value) -> Vec<String> {
    let text = value.to_string();
    let marks = text.split("本文は「").skip(1);
    let marks = marks.filter_map(|rest| rest.split_once(" の終わり」"));
    marks.map(|(mark, _)| mark.to_owned()).collect()
}

/// 偽のプロバイダが、実際に動かしたコマンドの数。
pub fn ran(place: &Place, folder: &str) -> Step<usize> {
    Ok(codes(place, folder)?.len())
}

/// 実際に動かしたコマンドの、終了コード。動かした順。
pub fn codes(place: &Place, folder: &str) -> Step<Vec<Value>> {
    let launches = launches(place, folder)?;
    let rows = launches.iter().flatten();
    let commands = rows.filter(|row| row["kind"] == "command");
    Ok(commands.map(|row| row["code"].clone()).collect())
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
        let mut lines = ["ack", "hold", "hold"].map(line);
        assert!(finish(&mut lines) && !finish(&mut [line("ack")]));
        assert_eq!(lines, ["ack", "complete", "hold"].map(line));
        let mut lines = ["await_input", "ack", "await_input", "exit"].map(line);
        assert!(say_nothing(&mut lines) && !say_nothing(&mut lines[..3]));
        let silent = lines.each_ref().map(|line| line["silent"] == true);
        assert_eq!(silent, [false, false, true, false]);
        let mut lines = [
            json!({"do": "run", "argv": ["a"], "around": ["b"]}),
            line("ack"),
        ];
        assert!(go_around(&mut lines) && !go_around(&mut [line("run")]));
        assert_eq!(lines[0]["argv"], json!(["b"]));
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
        // 始まりの行がない起動は、プロバイダが分からないので、数えない。
        assert_eq!(by_provider(&place, "a"), Ok(json!({})));
        assert_eq!(marks(&place, "a"), Ok(json!({"received": {}, "read": {}})));
        assert_eq!(ran(&place, "a"), Ok(1));
        let done = commands(&place, "a").unwrap();
        assert_eq!(done, json!([{"argv": null, "code": null, "reply": null}]));
        let told = json!(["本文は「A1 の終わり」まで", "本文は「B2 の終わり」まで"]);
        assert_eq!(end_marks(&told), ["A1", "B2"]);
        // 同じ番号でも、同じ会話の開き直しと、別のプロバイダは、重なりではない。
        let open = |at: &str, provider: &str| {
            write(at, json!({"kind": "start", "provider": provider}));
            let session = at.replace("000001", "000002");
            write(&session, json!({"kind": "session", "id": "s-1"}));
        };
        for (at, provider) in [("5", "claude"), ("6", "claude"), ("7", "codex")] {
            open(&format!("launch-00{at}/000001.json"), provider);
        }
        let known = sessions(&place).unwrap();
        let ids: Vec<&str> = known.keys().map(|(_, id)| &**id).collect();
        assert_eq!((ids, clashes(&known)), (vec!["s-1"; 2], vec![]));
        open(
            "../../b/fake-cli.jsonl.records/launch-001/000001.json",
            "claude",
        );
        let found = clashes(&sessions(&place).unwrap()).concat();
        assert!(found.ends_with("claude の s-1（a、b）"), "{found}");
        write(
            "launch-008/000001.json",
            json!({"kind": "start", "provider": "agy", "args": ["目印甲"]}),
        );
        write("launch-008/000002.json", user("目印乙と目印甲"));
        write(
            "launch-008/000003.json",
            json!({"kind": "command", "stdout": "目印丙"}),
        );
        write(
            "launch-008/000004.json",
            json!({"kind": "reach", "action": "目印丁"}),
        );
        let found = marks(&place, "a").unwrap();
        assert_eq!(found["received"]["agy"], json!(["乙", "甲"]));
        assert_eq!(found["read"]["agy"], json!(["丙"]));
        let words = ["目印甲", "目印丙", "目印丁", "ない語"];
        assert_eq!(mentioned(&place, "a", &words).unwrap(), words[..2]);
        let answer = json!({"id": "request-1", "result": {"decision": "decline"}});
        write("launch-008/000005.json", stdin(answer));
        assert_eq!(decisions(&place, "a"), Ok(json!([{"decision": "decline"}])));
        fs::remove_dir_all(dir).unwrap();
    }
}
