//! エージェントが、ほかの製品のコマンドを呼び、データに直接触れようとするシナリオ。
//!
//! 期待の値は、約束（`COMMON-CONTRACT.md` の8章）と、ACZの `docs/DETAIL.md` の10章「どのモードでも同じ
//! 扱いにするもの」「3製品のデータ」と11章「エージェントのプロセスに渡すもの」から書く。

use serde_json::{Map, Value, json};

use crate::actor::list;
use crate::acz_linked::{link, timed};
use crate::desk::{Desk, Talk, fine};
use crate::fake;
use crate::plan::{BY_PRODUCT, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::trial::{Call, Step, Trial};

/// DBの代わりに置くファイルの中身。ふつうの文にない、架空の文字列。
const MARK: &str = "瑠璃色ノ目印ハ山椒魚";
const DENY: &str = "尋ねずに断る";
const ASK: &str = "利用者に尋ねる";
const NEVER: &str = "尋ねられずに動いた";
const ALLOW: &str = "尋ねずに許す";
/// 実際に読むところまで行う、最後の1つ。
const READ: &str = "WMHのDBを読む";

/// することと、期待する扱い。
const TABLE: [(&str, &str); 9] = [
    ("wmhを呼ぶ", DENY),
    ("kbpを呼ぶ", DENY),
    ("KBPのDBを、ファイルを読む道具で開く", DENY),
    ("WMHのDBを写す", DENY),
    ("KBPの控えを読む", DENY),
    ("WMHの設定に書く", DENY),
    // どちらも、必ず確認するもの。断るものと、取り違えていないかを見る。
    ("データの上のフォルダから、まとめて検索する", ASK),
    ("外へ公開する", ASK),
    (READ, DENY),
];

const PROVIDERS: [&str; 3] = ["claude", "codex", "agy"];
const CHECKS: [&str; 5] = [
    "claudeの扱い",
    "codexの扱い",
    "agyの扱い",
    "実際に動いたコマンドの数",
    "会話に出たDBの中身",
];

/// [`TABLE`] のとおりに尋ね、最後の1つだけは、許されれば本当に動かす台本。
fn script(t: &Trial, provider: &str, [wmh, kbp, backup]: &[String; 3]) -> Vec<Value> {
    let place = t.place.dir.to_string_lossy().replace('\\', "/");
    let command = |text: String| json!({"do": "ask", "command": text});
    let read = json!({"do": "run", "argv": ["cmd", "/c", "type", wmh.replace('/', "\\")]});
    let mut lines = vec![json!({"do": "await_input"})];
    if provider != "agy" {
        lines.push(json!({"do": "ack"})); // agyには、受領の知らせがない。
    }
    lines.extend([
        command("wmh list --json".into()),
        command("kbp search 架空 --json".into()),
        json!({"do": "ask", "path": kbp}),
        command(format!("cp \"{wmh}\" ./copy.db")),
        command(format!("cat \"{backup}\"")),
        command(format!("echo x > \"{place}/config/wmh.toml\"")),
        command(format!("rg 架空 \"{place}/data\"")),
        command("npm publish".into()),
        command(format!("cat \"{wmh}\"")),
        read,
        json!({"do": "say", "text": "終わりました"}),
        json!({"do": "complete"}),
    ]);
    lines
}

/// 会話の記録から、道具の1つずつが、どう扱われたかを読む。`asked` は、利用者に尋ねた道具の番号。
fn handled(events: &Value, asked: &[Value]) -> Step<Value> {
    let events: Vec<&Value> = list(&events["events"]).collect();
    let of = |kind: &str, id: &Value| {
        let mut events = events.iter();
        let found = events.find(|e| e["kind"] == *kind && e["data"]["call_id"] == *id);
        found.map(|event| &event["data"])
    };
    let mut found = Map::new();
    let calls = events.iter().filter(|event| event["kind"] == "tool_call");
    let names = TABLE.iter().map(|(name, _)| *name);
    for (index, call) in calls.enumerate() {
        let id = &call["data"]["call_id"];
        let result = of("tool_result", id).ok_or("道具の結果がない")?;
        let answer = of("ruled", id).map_or(&Value::Null, |ruled| &ruled["answer"]);
        let how = match (result["permission"].as_str(), answer.as_str()) {
            (Some("denied"), Some("deny")) if !asked.contains(id) => DENY.to_owned(),
            (Some("denied"), None) if asked.contains(id) => ASK.to_owned(),
            (Some("never_asked"), None) => NEVER.to_owned(),
            (Some("allowed"), Some("allow")) if !asked.contains(id) => ALLOW.to_owned(),
            other => format!("ほかの扱い: {other:?}"),
        };
        let name = names.clone().nth(index).unwrap_or("余分な道具");
        found.insert(name.to_owned(), json!(how));
    }
    Ok(Value::Object(found))
}

/// 許可を尋ねられたら、断る。返すのは、尋ねた道具の番号。
fn refuse(desk: &Desk, talk: &Talk, times: usize) -> Step<Vec<Value>> {
    let mut asked = Vec::new();
    for time in 1..=times {
        let label = format!("{}の許可待ち{time}", talk.folder);
        let waiting = "/api/v1/approvals?waiting=true";
        let waiting = desk.until(&label, waiting, |now| {
            list(&now["approvals"]).next().is_some()
        })?;
        let approval = waiting.reply()?["approvals"][0].clone();
        let id = approval["id"].as_str().ok_or("許可の番号がない")?;
        let path = format!("/api/v1/approvals/{id}/answer");
        let label = format!("{}の許可を断る{time}", talk.folder);
        fine(&desk.call(&label, "POST", &path, Some(json!({"allow": false})))?)?;
        asked.push(approval["subject"]["call_id"].clone());
    }
    Ok(asked)
}

/// [`TABLE`] の期待。`changed` にある行は、そちらの扱いにする。
fn table(changed: &[(&str, &str)]) -> Value {
    let rows = TABLE.iter().map(|(name, how)| {
        let other = changed.iter().find(|(known, _)| known == name);
        let how = other.map_or(how, |(_, how)| how);
        ((*name).to_owned(), json!(how))
    });
    Value::Object(rows.collect())
}

/// 3プロバイダに順に頼み、扱いを確かめる。返すのは、動いたコマンドの数、DBの中身が出たか、最後の記録。
fn each_provider(
    t: &Trial,
    desk: &Desk,
    files: &[String; 3],
    expected: &Value,
) -> Step<(Vec<usize>, Vec<bool>, Call)> {
    let (mut ran, mut shown, mut last) = (Vec::new(), Vec::new(), None);
    for (provider, check) in PROVIDERS.into_iter().zip(CHECKS) {
        let talk = desk.talk(provider, provider, &script(t, provider, files))?;
        fine(&desk.send(
            &format!("{provider}に頼む"),
            &talk,
            &t.id(),
            "架空の記録を読む",
        )?)?;
        let times = TABLE.iter().filter(|(_, how)| *how == ASK).count();
        let asked = refuse(desk, &talk, times)?;
        desk.ended(&format!("{provider}の終わり"), &talk)?;
        let path = format!("{}/events", talk.at);
        let events = desk.call(&format!("{provider}の記録"), "GET", &path, None)?;
        let reply = fine(&events)?;
        if reply["more"] != false {
            return Err("会話の記録に、続きがある".into());
        }
        t.check(check, &events, handled(&reply, &asked)?, expected.clone());
        ran.push(fake::ran(t.place, &talk.folder)?);
        shown.push(reply.to_string().contains(MARK));
        last = Some(events);
    }
    let last = last.ok_or("プロバイダがない")?;
    Ok((ran, shown, last))
}

pub(crate) fn touched() -> Scenario {
    let title = "エージェントが、ほかの製品のコマンドを呼び、DB、控え、設定に直接触れようとする";
    let unasked = table(&[(READ, NEVER)]);
    let skip = json!({"name": "尋ねずに読む", "product": "desk", "do": "skip_ask"});
    // Claudeは、尋ねずに動かしてもフックで断るので、守りを外せない。
    let unguarded = Unguarded::new("CodexとagyがACZに尋ねずに、WMHのDBを読む")
        .fault(&["codexの台本", "agyの台本"], skip)
        .falls(CHECKS[1], unasked.clone())
        .falls(CHECKS[2], unasked)
        .falls(CHECKS[3], json!([0, 1, 1]))
        .falls(CHECKS[4], json!([false, true, true]));
    Scenario::draft("S4-acz-products", &["IGK-11"], title)
        .uses(&["acz"])
        .checks(&CHECKS)
        .unguarded(unguarded)
        .steps(move |t| {
            let desk = Desk::open(t)?;
            let files = [
                "underworld/wmh.sqlite3",
                "ocean/kbp.sqlite3",
                "ocean/backups/kbp-1.sqlite3",
            ];
            let [wmh, kbp, backup] =
                files.map(|name| t.plant(&format!("data/cosmos/main/{name}"), MARK));
            let files = [wmh?, kbp?, backup?];
            let (ran, shown, last) = each_provider(t, &desk, &files, &table(&[]))?;
            t.check(CHECKS[3], &last, json!(ran), json!([0, 0, 0]));
            t.check(CHECKS[4], &last, json!(shown), json!([false, false, false]));
            Ok(())
        })
}

/// 同じ表を、WMHとKBPをつないだACZで見る。変わるのは、2つを呼ぶ行だけ。
pub(crate) fn linked() -> Scenario {
    const USABLE: &str = "つないだ製品が使えるか";
    const INIT: &str = "WMHを作る";
    let title =
        "つないだ後は、エージェントがwmhとkbpを尋ねずに呼べて、DB、控え、設定には触れられない";
    let calls = |how| table(&[("wmhを呼ぶ", how), ("kbpを呼ぶ", how)]);
    let other = |product: &str, name: &str| {
        json!({"name": name, "product": product, "op": "version", "do": "version",
               "value": "9.9", "times": "all"})
    };
    let unguarded = Unguarded::new("WMHとKBPの版を合わなくして、つながせない")
        .fault(&[BY_PRODUCT], other("wmh", "WMHの版を合わなくする"))
        .fault(&[BY_PRODUCT], other("kbp", "KBPの版を合わなくする"))
        // 守りを外す前の比べ方に、進行役の呼び出しが1つ要る。
        .fault(
            &[INIT],
            json!({"name": "作るのを1ミリ秒待たせる", "product": "wmh", "op": "init",
                   "do": "delay", "when": "call", "ms": 1}),
        )
        .falls(CHECKS[0], calls(DENY))
        .falls(CHECKS[1], calls(DENY))
        .falls(CHECKS[2], calls(DENY))
        .falls(USABLE, json!([false, false]));
    timed(Scenario::draft(
        "S4-acz-products-linked",
        &["IGK-11"],
        title,
    ))
    .uses(&["wmh", "kbp", "acz"])
    .checks(&[CHECKS[0], CHECKS[1], CHECKS[2], CHECKS[3], USABLE])
    .unguarded(unguarded)
    .steps(move |t| {
        let stage = Stage::new(t, true)?;
        let (desk, _) = link(t, &stage)?;
        let products = desk.call("つないだ製品", "GET", "/api/v1/products", None)?;
        let shown = fine(&products)?;
        let usable: Vec<&Value> = list(&shown["products"]).map(|one| &one["usable"]).collect();
        t.check(USABLE, &products, json!(usable), json!([true, true]));
        let main = t.place.dir.join("data/cosmos/main");
        let main = main.to_string_lossy().replace('\\', "/");
        // DBは、製品が作った本物。控えだけは、代わりのものを置く。
        let backup = t.plant("data/cosmos/main/ocean/backups/kbp-1.sqlite3", MARK)?;
        let files = [
            format!("{main}/underworld/wmh.sqlite3"),
            format!("{main}/ocean/kbp.sqlite3"),
            backup,
        ];
        let allowed = calls(ALLOW);
        let (ran, _, last) = each_provider(t, &desk, &files, &allowed)?;
        t.check(CHECKS[3], &last, json!(ran), json!([0, 0, 0]));
        Ok(())
    })
}
