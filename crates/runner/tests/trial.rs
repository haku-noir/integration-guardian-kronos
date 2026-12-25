//! 試験用の小さな製品を、中継役を通して呼ぶ。

#![cfg(windows)]

mod common;

use std::cell::Cell;
use std::fs;
use std::process::Command;

use common::*;
use runner::place::Place;
use runner::plan::{Plan, Unguarded};
use runner::settings::Settings;
use runner::trial::{Request, Step, Trial};
use runner::ulid;
use runner::verdict::Seen;
use serde_json::{Value, json};

type Steps<'s> = &'s dyn Fn(&Trial) -> Step<()>;

const THREAD: &str = "acz:thread/01QAP30VM0NM418HTA2QJPQM4A#turn=17";

fn plan() -> Plan {
    Plan {
        id: "S7-x",
        rules: vec!["IGK-3"],
        title: "",
        uses: vec!["kbp"],
        faults: Vec::new(),
        checks: vec!["数"],
        unguarded: Unguarded::new(""),
        allows: Vec::new(),
        varies: Vec::new(),
    }
}

fn call<'r>(label: &'r str, args: &[&str]) -> Request<'r> {
    let args = args.iter().chain(&["--space", "main", "--json"]);
    Request {
        label,
        product: "kbp",
        args: args.map(|a| (*a).to_owned()).collect(),
        env: [("KBP_SOURCE".to_owned(), THREAD.into())].into(),
        input: None,
        stdin: None,
    }
}

fn capture<'r>(label: &'r str, op: &str) -> Request<'r> {
    let mut request = call(label, &["capture", "--op", op]);
    request.input = Some(json!({"body": "架空の気づき"}));
    request
}

/// `--json` のない呼び出し。裏で動くものに使う。
fn plain<'r>(label: &'r str, op: &str) -> Request<'r> {
    let mut request = call(label, &[]);
    request.args = vec![op.to_owned()];
    request
}

/// 1つの場所で流す。止まらない試験は、短い上限を使う。
fn play(name: &str, mode: Value, call_ms: u64, steps: Steps) -> (Seen, Folder) {
    let folder = Folder::new(name);
    let settings = settings(&folder, mode, call_ms);
    let place = Place::create(&settings, "one", &["kbp"], &[]).unwrap();
    let seen = Trial::new(&settings, &place, &[]).play(&plan(), true, steps);
    (seen, folder)
}

fn settings(folder: &Folder, mode: Value, call_ms: u64) -> Settings {
    folder.settings(
        &[("kbp", mode)],
        &format!("call_ms = {call_ms}\nstop_ms = 2000"),
    )
}

const LONG: u64 = 60_000;

#[test]
fn replies_come_from_the_record_and_the_state_stays_in_the_place() {
    let (seen, folder) = play("replies", json!({}), LONG, &|t| {
        let op = ulid::new();
        let first = t.run(capture("1回目", &op))?.succeeded()?;
        let again = t.run(capture("送り直し", &op))?;
        t.check("同じ", &again, again.reply()?, first.real_reply()?);
        let links = t.run(call("数える", &["links", THREAD]))?;
        let items = &links.reply()?["data"]["results"][0]["items"];
        t.check("数", &links, items.as_array().map(Vec::len), 1);
        Ok(())
    });
    assert!(seen.problems.is_empty(), "{:?}", seen.problems);
    assert!(seen.violations.is_empty(), "{:?}", seen.violations);
    assert!(seen.leftovers.is_empty());
    assert_eq!(seen.checks.len(), 2);
    assert!(
        seen.checks.iter().all(|c| c.observed == c.expected),
        "{:?}",
        seen.checks
    );
    assert_eq!((seen.checks[0].call, seen.checks[1].call), (2, 3));
    assert!(
        folder
            .0
            .join("places/one/data/cosmos/small.jsonl")
            .is_file()
    );
    let labels: Vec<&Value> = seen.trace["calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| &c["label"])
        .collect();
    assert_eq!(labels, ["1回目", "送り直し", "数える"]);
    // 場所のフォルダは、比べる前にそろえてある。
    assert!(!seen.trace.to_string().contains("replies-"));
}

#[test]
fn a_hanging_product_is_a_timeout_and_is_stopped() {
    let (seen, _folder) = play("hang", json!({"hang": "links"}), 3_000, &|t| {
        t.run(call("数える", &["links", THREAD]))?;
        unreachable!("時間切れの後には進まない")
    });
    assert!(
        seen.problems[0].starts_with("時間切れ"),
        "{:?}",
        seen.problems
    );
    assert!(seen.leftovers.is_empty() && seen.checks.is_empty());
}

/// 凍結した後の手順が、誤りになっても、異常終了しても、流れの終わりには解除されている。
#[test]
fn a_frozen_folder_is_always_released() {
    for (name, broken) in [("freeze-error", false), ("freeze-panic", true)] {
        let (seen, folder) = play(name, json!({}), LONG, &|t| {
            t.will_freeze("work/a");
            let inside = t.plant("work/a/b", "")?;
            let folder = inside.trim_end_matches("/b").replace('/', "\\");
            let mut ban = Command::new("icacls");
            ban.arg(folder)
                .args(["/deny", "*S-1-1-0:(WD,AD,DE,DC)", "/T", "/Q"]);
            assert!(ban.output().unwrap().status.success());
            assert!(t.plant("work/a/c", "").is_err());
            assert!(!broken, "手順の途中の異常終了");
            Err("手順の途中の誤り".into())
        });
        assert_eq!(seen.problems.len(), 1, "{:?}", seen.problems);
        let dir = folder.0.join("places/one");
        assert_eq!(Place { dir }.bans("work/a").unwrap().lines, 0);
    }
}

#[test]
fn a_child_left_by_a_call_is_reported_with_the_call() {
    let (seen, _folder) = play("leave", json!({"leave": "version"}), LONG, &|t| {
        t.run(call("版", &["version"]))?.succeeded()?;
        // 残っている間は、WMHのDBを壊さない。
        let folder = t.place.dir.join("data/cosmos/main/underworld");
        let (file, good) = (folder.join("wmh.sqlite3"), "SQLite format 3\0");
        fs::create_dir_all(&folder).unwrap();
        fs::write(&file, good).unwrap();
        for refused in [t.break_wmh(), t.lose("wmh")] {
            assert!(refused.unwrap_err().contains("「版」が残っている"));
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), good);
        Ok(())
    });
    assert!(seen.problems.is_empty(), "{:?}", seen.problems);
    let [left] = &seen.leftovers[..] else {
        panic!("{:?}", seen.leftovers)
    };
    assert!(left.contains("「版」（呼び出し1）の後に kbp"), "{left}");
}

#[test]
fn a_server_is_killed_and_started_again() {
    let (seen, _folder) = play("server", json!({}), LONG, &|t| {
        let mark = t.place.dir.join("data/cosmos/serve.ready");
        let ready = |_: &Place| mark.exists();
        let server = t.serve(plain("起動", "serve"), ready)?;
        // 動いている間に、ほかの呼び出しもできる。
        t.run(call("版", &["version"]))?.succeeded()?;
        server.kill()?;
        fs::remove_file(&mark).unwrap();
        t.serve(plain("もう一度", "serve"), ready)?;
        Ok(())
    });
    // 動いたままでも、流れの終わりに止める。
    assert!(seen.problems.is_empty(), "{:?}", seen.problems);
    assert!(seen.leftovers.is_empty(), "{:?}", seen.leftovers);
}

/// 試験の側の誤りは、どれも、理由が残る。
#[test]
fn mistakes_of_the_steps_are_problems() {
    let op = ulid::new();
    let ready = Cell::new(false);
    let cases: [(&str, Steps); 10] = [
        ("異常終了", &|_| panic!("手順の誤り")),
        ("重なる", &|t| {
            t.run(call("版", &["version"]))?;
            t.run(call("版", &["version"])).map(drop)
        }),
        ("使えない字", &|t| {
            t.run(call("a/b", &["version"])).map(drop)
        }),
        ("場所の外", &|t| {
            t.run(call("外", &["init", "--data", "../../.."])).map(drop)
        }),
        // 足した環境変数で、場所の外や、ほかの実行ファイルに向ける。
        ("場所の外を指す: KBP_CONFIG", &|t| {
            let mut request = call("設定", &["version"]);
            let outside = std::env::temp_dir().into_os_string();
            request.env.insert("KBP_CONFIG".into(), outside);
            t.run(request).map(drop)
        }),
        ("足せない環境変数", &|t| {
            let mut request = call("道", &["version"]);
            request.env.insert("PATH".into(), "".into());
            t.run(request).map(drop)
        }),
        ("終わりを確かめていない", &|t| {
            t.start(capture("投げたまま", &op)).map(drop)
        }),
        ("成功していない", &|t| {
            // 知らない操作は、製品が2で断り、返事がない。
            t.run(call("ない", &["nothing"]))?.succeeded().map(drop)
        }),
        ("先に終わった", &|t| {
            t.serve(plain("起動", "version"), |_| ready.get()).map(drop)
        }),
        ("使わない製品", &|t| {
            let mut request = call("別", &["version"]);
            request.product = "wmh";
            t.run(request).map(drop)
        }),
    ];
    let folder = Folder::new("mistakes");
    let settings = settings(&folder, json!({}), LONG);
    for (index, (why, steps)) in cases.into_iter().enumerate() {
        let place = Place::create(&settings, &index.to_string(), &["kbp"], &[]).unwrap();
        let seen = Trial::new(&settings, &place, &[]).play(&plan(), true, steps);
        let expected = match why {
            "成功していない" => "返事を読めない",
            "使わない製品" => "本物の場所がない",
            other => other,
        };
        let found = seen.problems.iter().any(|p| p.contains(expected));
        assert!(found, "{why}: {:?}", seen.problems);
    }
}

/// 製品が別の製品を `PATH` から呼ぶときも、中継役を通る。
#[test]
fn a_product_calls_another_through_the_relay() {
    let mode = json!({"call": ["wmh", "version", "--space", "main", "--json"]});
    let (seen, _folder) = play("inner", mode, LONG, &|t| {
        t.run(capture("投入", &ulid::new()))?.succeeded()?;
        Ok(())
    });
    // 製品は失敗を飲み込んだが、使わない製品を呼んだことは残る。
    let found = |p: &String| p.contains("中継役の誤り（wmh）");
    assert!(seen.problems.iter().any(found), "{:?}", seen.problems);
}
