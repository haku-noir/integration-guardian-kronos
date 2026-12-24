//! `contracts/` の例を「本物の返事」として照合し、壊した例では違反が見つかることを確かめる。

use std::fs;
use std::path::{Path, PathBuf};

use contract_check::{Contract, Exchange, Kind, Report, load};
use serde_json::{Value, json};

#[derive(Clone)]
struct Example {
    name: String,
    args: Vec<String>,
    input: Option<Vec<u8>>,
    reply: Value,
    exit: i32,
}

fn contracts() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../contracts")
}

fn all() -> Vec<(Contract, Vec<Example>)> {
    ["wmh", "kbp", "acz"]
        .map(|product| {
            let folder = contracts().join(format!("{product}-io/examples"));
            let list: Vec<Example> = fs::read_dir(folder)
                .unwrap()
                .map(|entry| example(&entry.unwrap().path()))
                .collect();
            assert!(!list.is_empty(), "{product}");
            (load(&contracts(), product).unwrap(), list)
        })
        .into()
}

fn example(path: &Path) -> Example {
    let file: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    let args: Vec<String> = file["argv"].as_array().unwrap()[1..]
        .iter()
        .map(|a| a.as_str().unwrap().to_owned())
        .collect();
    let has_input = args.iter().any(|a| a == "--input");
    Example {
        name: path.file_stem().unwrap().to_string_lossy().into_owned(),
        input: (has_input && !file["input"].is_null())
            .then(|| file["input"].to_string().into_bytes()),
        args,
        reply: file["stdout"].clone(),
        exit: file["exit"].as_i64().unwrap() as i32,
    }
}

fn check(contract: &Contract, e: &Example, stdout: &[u8], stderr: Option<&str>) -> Report {
    let exchange = Exchange {
        args: &e.args,
        input: e.input.as_deref(),
        stdout,
        stderr: stderr.map(str::as_bytes),
        exit: e.exit,
    };
    contract.check(&exchange).expect("例は --json を持つ")
}

fn kinds(report: &Report) -> Vec<Kind> {
    report.violations.iter().map(|v| v.kind).collect()
}

#[test]
fn examples_have_no_product_violation() {
    let mut caller_errors = 0;
    for (contract, list) in all() {
        for e in &list {
            let report = check(&contract, e, e.reply.to_string().as_bytes(), None);
            assert!(report.op.is_some(), "{}", e.name);
            // 入力をわざと壊した例は、呼ぶ側の違反になり、返事は invalid_input。
            let caller = report
                .violations
                .iter()
                .all(|v| v.kind == Kind::CallerInput);
            assert!(caller, "{}: {:?}", e.name, report.violations);
            if !report.violations.is_empty() {
                assert_eq!(e.reply["error"]["code"], "invalid_input", "{}", e.name);
                caller_errors += 1;
            }
        }
    }
    assert!(caller_errors > 0, "壊れた入力の例が、照合されていない");
}

#[test]
fn broken_examples_are_found_by_kind() {
    type Break = fn(&mut Example) -> Vec<u8>;
    let text = |e: &Example| e.reply.to_string().into_bytes();
    let breaks: [(Kind, Break); 8] = [
        (Kind::Shape, |e| {
            e.reply.as_object_mut().unwrap().remove("space");
            e.reply.to_string().into_bytes()
        }),
        (Kind::Shape, |e| {
            let field = if e.reply["ok"] == true {
                &mut e.reply["warnings"]
            } else {
                &mut e.reply["error"]["message"]
            };
            *field = json!(1);
            e.reply.to_string().into_bytes()
        }),
        (Kind::ExitCode, |e| {
            e.exit += 1;
            e.reply.to_string().into_bytes()
        }),
        (Kind::Version, |e| {
            e.reply["contract"] = json!("0.8");
            e.reply.to_string().into_bytes()
        }),
        (Kind::OpId, |e| {
            if let Some(i) = e.args.iter().position(|a| a == "--op") {
                e.args.drain(i..i + 2);
            }
            e.args
                .extend(["--op".into(), "01HZZZZZZZZZZZZZZZZZZZZZZZ".into()]);
            e.reply["op"] = json!("01HYYYYYYYYYYYYYYYYYYYYYYY");
            e.reply.to_string().into_bytes()
        }),
        (Kind::Output, |e| {
            [b"\xef\xbb\xbf".as_slice(), e.reply.to_string().as_bytes()].concat()
        }),
        (Kind::Output, |e| {
            format!("{0}\n{0}\n", e.reply).into_bytes()
        }),
        (Kind::Output, |_| vec![b'"', 0xff, b'"']),
    ];
    for (contract, mut list) in all() {
        for e in &mut list {
            let before = kinds(&check(&contract, e, &text(e), None));
            for (i, (kind, broken)) in breaks.iter().enumerate() {
                let mut copy = Example {
                    name: e.name.clone(),
                    args: e.args.clone(),
                    input: e.input.clone(),
                    reply: e.reply.clone(),
                    exit: e.exit,
                };
                let stdout = broken(&mut copy);
                let after = kinds(&check(&contract, &copy, &stdout, None));
                assert!(!before.contains(kind), "{}", e.name);
                assert!(after.contains(kind), "{} {i}番目: {after:?}", e.name);
            }
        }
    }
}

#[test]
fn data_shape_of_each_operation_is_checked() {
    for (contract, list) in all() {
        for e in list.iter().filter(|e| e.reply["ok"] == true) {
            let mut reply = e.reply.clone();
            reply["data"] = json!({});
            let report = check(&contract, e, reply.to_string().as_bytes(), None);
            let data = report.violations.iter().any(|v| v.at.starts_with("$.data"));
            assert!(data, "{}: {:?}", e.name, report.violations);
        }
    }
}

#[test]
fn change_needs_exactly_one_op_line_that_matches() {
    let mut changes = 0;
    for (contract, list) in all() {
        for e in &list {
            let (Some(id), Some(_)) =
                (e.reply["op"].as_str(), e.args.iter().find(|a| *a == "--op"))
            else {
                continue;
            };
            changes += 1;
            let stdout = e.reply.to_string();
            let found = |stderr: &str| {
                let report = check(&contract, e, stdout.as_bytes(), Some(stderr));
                kinds(&report).contains(&Kind::StderrOp)
            };
            assert!(!found(&format!("op: {id}\r\n途中の表示\n")), "{}", e.name);
            assert!(found(""), "{}", e.name);
            assert!(found(&format!("op: {id}\nop: {id}\n")), "{}", e.name);
            assert!(found("op: 01HZZZZZZZZZZZZZZZZZZZZZZZ\n"), "{}", e.name);
        }
    }
    assert!(changes > 0);
}

#[test]
fn references_unknown_operations_and_calls_without_json() {
    let contract = load(&contracts(), "wmh").unwrap();
    let report = |args: &[&str], input: Option<&str>, stdout: &Value| {
        let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
        contract.check(&Exchange {
            args: &args,
            input: input.map(str::as_bytes),
            stdout: stdout.to_string().as_bytes(),
            stderr: Some(b""),
            exit: 1,
        })
    };
    let failure = |refs: Value| {
        json!({"contract": "0.9", "ok": false, "space": null, "op": null, "error": {
            "code": "not_found", "message": "ない", "rule": null,
            "refs": [], "missing": [], "next": refs}})
    };
    assert!(report(&["show"], None, &failure(json!([]))).is_none());
    let unknown = report(&["task", "fly", "--json"], None, &failure(json!([]))).unwrap();
    assert_eq!(kinds(&unknown), [Kind::UnknownOp]);
    // 返事に操作IDがない断りには、標準エラーの行を求めない。
    let refused = report(&["task", "add", "--json"], None, &failure(json!([]))).unwrap();
    assert_eq!(refused.op.as_deref(), Some("task add"));
    assert_eq!(kinds(&refused), []);
}

const ID: &str = "01QAP8QZ00A4NDQJD9EBAP5VM3";

fn exchange(product: &str, args: &[&str], input: Option<&str>, reply: &Value) -> Report {
    let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
    let exit = i32::from(reply["ok"] == false);
    let contract = load(&contracts(), product).unwrap();
    let report = contract.check(&Exchange {
        args: &args,
        input: input.map(str::as_bytes),
        stdout: reply.to_string().as_bytes(),
        stderr: None,
        exit,
    });
    report.expect("--json を持つ")
}

fn refusal(refs: Value) -> Value {
    json!({"contract": "0.9", "ok": false, "space": null, "op": null, "error": {
        "code": "not_found", "message": "git:setup と wmh:task/abc の話", "rule": null,
        "refs": refs, "missing": [], "next": ["wmh:task/abc"]}})
}

#[test]
fn references_are_checked_where_the_shape_puts_them() {
    let good = [
        format!("wmh:task/{ID}@2#sec=a%20b"),
        format!("wmh:run/{ID}#sec=a@1"),
        format!("kbp:entry/{ID}#line=10"),
        format!("kbp:source/{ID}@1#line=10-20"),
        format!("kbp:source/{ID}@1#page=3"),
        format!("kbp:source/{ID}@1#t=509.5"),
        format!("kbp:source/{ID}@1#t=509.5-518.7"),
        format!("acz:thread/{ID}#turn=12-15"),
        format!("acz:workspace/{ID}"),
        "git:repo@1234567:docs/a.md#line=1".to_owned(),
        "git:repo@1234567".to_owned(),
        "ad:thread/0a1b#seq=3..3".to_owned(),
        "wp:x".to_owned(),
    ];
    // 題や本文、次の手の文は、見た目が参照でも調べない。
    let report = exchange("kbp", &["show", "--json"], None, &refusal(json!(good)));
    assert_eq!(kinds(&report), [], "{:?}", report.violations);
    for bad in [
        format!("wmh:task/{}", ID.to_lowercase()),
        format!("wmh:task/{ID}@0"),
        format!("wmh:Task/{ID}"),
        format!("wmh:task/{ID}#sec=a b"),
        format!("wmh:task/{ID}#seq=1"),
        format!("wmh:task/{ID}#line=0"),
        format!("wmh:task/{ID}#line=1-"),
        format!("wmh:task/{ID}#page=1-2"),
        format!("wmh:task/{ID}#t=.5"),
        format!("wmh:task/{ID}#turn=a"),
        "kbp:entry/1".to_owned(),
        "git:repo:docs/a.md".to_owned(),
        "git:repo@1234567#line=1".to_owned(),
        format!("wmh:project/{ID}@1"),
        format!("wmh:actor/{ID}@2"),
        format!("wmh:run/{ID}@1#sec=a"),
        format!("acz:profile/{ID}@1"),
        format!("acz:workspace/{ID}@1"),
    ] {
        let found = exchange("kbp", &["show", "--json"], None, &refusal(json!([bad])));
        assert_eq!(kinds(&found), [Kind::Reference], "{bad}");
        assert_eq!(found.violations[0].at, "$.error.refs[0]");
        let input = json!({"body": "git:setup", "refs": [bad]}).to_string();
        let report = exchange(
            "kbp",
            &["capture", "--json"],
            Some(&input),
            &refusal(json!([])),
        );
        let found = kinds(&report);
        assert!(!found.is_empty(), "{bad}");
        assert!(found.iter().all(|k| *k == Kind::CallerInput), "{found:?}");
    }
    // 形が `*_ref` を使わず、正規表現を直接書いた参照の場所も調べる。
    let reply = json!({"contract": "0.9", "ok": true, "space": "main", "op": null,
        "warnings": [], "more": {"limited": 0, "withheld": 0, "next": null},
        "data": {"ref": format!("wmh:task/{ID}#line=x"), "can_ready": true,
            "missing": [], "notes": []}});
    let report = exchange("wmh", &["task", "check", "--json"], None, &reply);
    assert_eq!(kinds(&report), [Kind::Reference], "{:?}", report.violations);
    assert_eq!(report.violations[0].at, "$.data.ref");
}

/// 成功した例を1か所ずつ壊し、指定の場所の違反が見つかることを確かめる。壊せた数を返す。
fn broken_success(kind: Kind, at: &str, broken: impl Fn(&mut Example) -> bool) -> usize {
    let mut count = 0;
    for (contract, mut list) in all() {
        for e in list.iter_mut().filter(|e| e.reply["ok"] == true) {
            if !broken(e) {
                continue;
            }
            count += 1;
            let report = check(&contract, e, e.reply.to_string().as_bytes(), None);
            let found = |v: &contract_check::Violation| v.kind == kind && v.at == at;
            let violations = &report.violations;
            assert!(violations.iter().any(found), "{}: {violations:?}", e.name);
        }
    }
    count
}

#[test]
fn searching_by_words_does_not_count_withheld() {
    let count = broken_success(Kind::Shape, "$.more.withheld", |e| {
        let by_words = ["find", "search", "match"].contains(&e.args[0].as_str());
        if by_words {
            e.reply["more"]["withheld"] = json!(0);
        }
        by_words
    });
    assert!(count > 2);
}

#[test]
fn a_successful_change_has_an_operation_id() {
    let count = broken_success(Kind::OpId, "$.op", |e| {
        let change = e.reply["op"].is_string();
        if let Some(i) = e.args.iter().position(|a| a == "--op") {
            e.args.drain(i..i + 2);
        }
        e.reply["op"] = Value::Null;
        change
    });
    assert!(count > 0);
    // IDを読む前の断りは、`--op` を渡していても `null` でよい。
    let args = ["capture", "--op", ID, "--json"];
    let report = exchange("kbp", &args, None, &refusal(json!([])));
    assert_eq!(kinds(&report), [], "{:?}", report.violations);
}

#[test]
fn version_resolve_and_times_are_checked() {
    let count = broken_success(Kind::Version, "$.data.contract", |e| {
        let version = e.args[0] == "version";
        if version {
            e.reply["data"]["contract"] = json!("0.8");
        }
        version
    });
    assert_eq!(count, 3);
    let count = broken_success(Kind::Shape, "$.data.items", |e| {
        let resolve = e.args[0] == "resolve";
        if resolve {
            e.args.insert(1, format!("wmh:task/{ID}"));
        }
        resolve
    });
    assert!(count > 0);
    for time in ["2030-02-30T00:00:00.000Z", "2030-01-01T24:00:00.000Z"] {
        let count = broken_success(Kind::Shape, "$.data.items[0].updated_at", |e| {
            let has =
                e.args[0] == "resolve" && e.reply["data"]["items"][0]["updated_at"].is_string();
            if has {
                e.reply["data"]["items"][0]["updated_at"] = json!(time);
            }
            has
        });
        assert!(count > 0);
    }
}

/// 約束は、参照とオプションの順を決めていない。値の参照（`--as`）は、渡した参照に数えない。
#[test]
fn references_are_counted_wherever_they_are_placed() {
    let mut tried = 0;
    for (contract, list) in all() {
        let resolves = |e: &&Example| e.args[0] == "resolve" && e.reply["ok"] == true;
        for e in list.iter().filter(resolves) {
            tried += 1;
            let options = e.args.iter().position(|a| a.starts_with("--")).unwrap();
            let (given, options) = e.args[1..].split_at(options - 1);
            let actor = ["--as".to_owned(), format!("wmh:actor/{ID}")];
            let flag = ["--show-restricted".to_owned()];
            let last = [&e.args[..1], &actor, options, given].concat();
            let among = [&e.args[..1], &given[..1], options, &flag, &given[1..]].concat();
            for args in [last, among] {
                let count = |args: Vec<String>| {
                    let mut moved = e.clone();
                    moved.args = args;
                    let report = check(&contract, &moved, e.reply.to_string().as_bytes(), None);
                    report.violations.len()
                };
                assert_eq!(count(args.clone()), 0, "{}: {args:?}", e.name);
                let more = [args, vec![format!("wmh:task/{ID}")]].concat();
                assert_eq!(count(more), 1, "{}", e.name);
            }
        }
    }
    assert!(tried > 0);
}

#[test]
fn space_of_the_reply_follows_the_argument() {
    let mut given = 0;
    for (contract, list) in all() {
        for e in list
            .iter()
            .filter(|e| e.args.iter().any(|a| a == "--space"))
        {
            given += 1;
            let found = |space: Value| {
                let mut reply = e.reply.clone();
                reply["space"] = space;
                let report = check(&contract, e, reply.to_string().as_bytes(), None);
                kinds(&report).contains(&Kind::Space)
            };
            assert!(found(json!("other-space")), "{}", e.name);
            // 領域が決まる前の断りは `null`。
            assert!(!found(Value::Null), "{}", e.name);
        }
    }
    assert!(given > 0);
}
