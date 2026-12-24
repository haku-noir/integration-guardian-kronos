//! 2製品の `init` が重なる場面（約束1章の `cosmos.toml`）。別々のデータの根元で始める。
//!
//! 先後の2通りは、シナリオ（S10）で流す。まったく同時の場合は、どちらが勝つかが毎回変わるので、
//! シナリオにせず、[`race`] で決まった回数だけ繰り返す。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Barrier;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::actor::SPACE;
use crate::place::Place;
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::settings::{Settings, files};
use crate::trial::{Step, Trial};
use crate::ulid;
use crate::verdict::Outcome;

/// 同時に始める2製品。
pub const PAIR: [&str; 2] = ["wmh", "kbp"];

/// 製品ごとの、別々のデータの根元。
fn root(place: &Place, product: &str) -> Step<PathBuf> {
    let root = place.dir.join("data").join(product).join("cosmos");
    fs::create_dir_all(&root).map_err(|e| format!("データの根元を作れない: {e}"))?;
    Ok(root)
}

/// `path` が、何番目の場所か。書き方の違い（区切り、大文字）は見ない。
fn index_of(path: &str, roots: &[PathBuf; 2]) -> Option<usize> {
    let path = Path::new(path).canonicalize().ok()?;
    roots
        .iter()
        .position(|r| r.canonicalize().is_ok_and(|r| r == path))
}

/// `cosmos.toml` に残った場所が、何番目か。
fn owner(place: &Place, roots: &[PathBuf; 2]) -> Step<Option<usize>> {
    let text = place.read_file(&place.dir.join("config/cosmos.toml"))?;
    let table = toml::from_str::<toml::Table>(&String::from_utf8_lossy(&text));
    let table = table.map_err(|_| "cosmos.toml を、TOMLとして読めない")?;
    let root = table.get("data_root").and_then(|root| root.as_str());
    Ok(index_of(
        root.ok_or("cosmos.toml に data_root がない")?,
        roots,
    ))
}

/// `created`（作った）か、断りの記号。
fn answer(reply: &Value) -> String {
    let told = [&reply["error"]["code"], &reply["data"]["settings"]];
    let told = told.into_iter().find_map(Value::as_str);
    told.unwrap_or("読めない").to_owned()
}

/// 先の側が作った後に、後の側が別の場所で作ろうとする。
pub fn one_after_another(id: &'static str, order: [&'static str; 2]) -> Scenario {
    let title = "2製品の init を、別々のデータの根元で続けて行う";
    let row = json!({"name": "先の側を止める", "product": order[0], "op": "init",
                     "do": "stop_before"});
    Scenario::draft(id, &["IGK-3"], title)
        .uses(&PAIR)
        .checks(&[
            "先の答え",
            "後の答え",
            "cosmos.toml の場所",
            "ファイルのある側",
        ])
        .unguarded(
            Unguarded::new("先の側を、保存の前に止める")
                .fault(&["先"], row)
                .falls("先の答え", "返事なし")
                .falls("後の答え", "created")
                .falls("cosmos.toml の場所", "後")
                .falls("ファイルのある側", json!(["後"])),
        )
        .steps(move |t| two_inits(t, order))
}

fn two_inits(t: &Trial, order: [&'static str; 2]) -> Step<()> {
    let sides = ["先", "後"];
    let roots = [root(t.place, order[0])?, root(t.place, order[1])?];
    let run = |index: usize| {
        let ask = t.person("").ask(order[index], sides[index], &["init"]);
        let name = format!("{}_DATA", order[index].to_ascii_uppercase());
        let ask = ask.op(&t.id()).env(&name, &roots[index]);
        ask.input(json!({"admin_name": "架空の利用者"})).run()
    };
    let (one, two) = (run(0)?, run(1)?);
    let told = one
        .reply()
        .map_or("返事なし".to_owned(), |reply| answer(&reply));
    t.check("先の答え", &one, told, "created");
    t.check("後の答え", &two, answer(&two.reply()?), "blocked");
    let owner = owner(t.place, &roots)?.map(|index| sides[index]);
    t.check("cosmos.toml の場所", &two, owner, "先");
    let has = [!files(&roots[0])?.is_empty(), !files(&roots[1])?.is_empty()];
    let has: Vec<&str> = (0..2).filter(|&i| has[i]).map(|i| sides[i]).collect();
    t.check("ファイルのある側", &two, has, json!(["先"]));
    Ok(())
}

/// 同時に始めた1回で見えたもの。並びは [`PAIR`] のとおり。
#[derive(Debug)]
struct Turn {
    answers: [String; 2],
    /// 返事の場所が、何番目の場所か。
    told: [Option<usize>; 2],
    /// `cosmos.toml` の場所が、何番目の場所か。
    owner: Option<usize>,
    /// データの根元に、ファイルがあるか。
    files: [bool; 2],
}

/// 勝った側。約束に合わなければ、その理由。
fn judge(turn: &Turn) -> Result<usize, String> {
    let made: Vec<usize> = (0..2).filter(|&i| turn.answers[i] == "created").collect();
    let [won] = made[..] else {
        return Err(format!("「作った」が {} つ: {turn:?}", made.len()));
    };
    let lost = 1 - won;
    let wrong = [
        (
            turn.told[won] != Some(won),
            "答えた場所が、自分の場所でない",
        ),
        (
            turn.owner != Some(won),
            "cosmos.toml の場所が、「作った」側でない",
        ),
        (
            turn.answers[lost] != "blocked",
            "負けた側が、blocked で断らない",
        ),
        (turn.files[lost], "負けた側が、ファイルを残した"),
        (!turn.files[won], "「作った」側に、ファイルがない"),
    ];
    match wrong.iter().find(|(bad, _)| *bad) {
        Some((_, why)) => Err(format!("{why}: {turn:?}")),
        None => Ok(won),
    }
}

/// 同時の `init` を `times` 回繰り返す。1回でも外れたら不合格、読めなければ無効。
///
/// 守りを外した流れを作れないので、合格の記録には入れない。
pub fn race(settings: &Settings, id: &str, times: usize) -> (Outcome, Value) {
    let mut worst = if times == 0 {
        Outcome::Invalid
    } else {
        Outcome::Pass
    };
    let (mut wins, mut wrong) = ([0, 0], Vec::new());
    for number in 1..=times {
        let name = format!("{id}/init-{number}");
        let dir = settings.places.join(&name);
        let (outcome, reason) = match one_turn(settings, &name).map(|turn| judge(&turn)) {
            Ok(Ok(won)) => {
                wins[won] += 1;
                let _ = Place { dir }.remove();
                continue;
            }
            Ok(Err(reason)) => (Outcome::Fail, reason),
            Err(reason) => (Outcome::Invalid, reason),
        };
        worst = worst.max(outcome);
        wrong.push(json!({"turn": number, "outcome": outcome, "reason": reason, "place": dir}));
    }
    let _ = fs::remove_dir(settings.places.join(id));
    let wins = json!({PAIR[0]: wins[0], PAIR[1]: wins[1]});
    (worst, json!({"times": times, "wins": wins, "wrong": wrong}))
}

fn one_turn(settings: &Settings, name: &str) -> Step<Turn> {
    let place = Place::create(settings, name, &PAIR, &[])?;
    let roots = [root(&place, PAIR[0])?, root(&place, PAIR[1])?];
    let commands = [command(&place, 0, &roots)?, command(&place, 1, &roots)?];
    let (gate, limit) = (Barrier::new(2), settings.limits.call());
    let replies = thread::scope(|scope| {
        let gate = &gate;
        let start = |command| scope.spawn(move || reply(command, gate, limit));
        commands
            .map(start)
            .map(|run| run.join().unwrap_or(Err("異常終了した".into())))
    });
    let [one, two] = replies;
    let replies = [one?, two?];
    let root = |reply: &Value| index_of(reply["data"]["data_root"].as_str()?, &roots);
    Ok(Turn {
        answers: [answer(&replies[0]), answer(&replies[1])],
        told: [root(&replies[0]), root(&replies[1])],
        owner: owner(&place, &roots)?,
        files: [!files(&roots[0])?.is_empty(), !files(&roots[1])?.is_empty()],
    })
}

/// 中継役を通さず、本物を直接呼ぶ。始まりのずれを、小さくするため。
fn command(place: &Place, index: usize, roots: &[PathBuf; 2]) -> Step<Command> {
    let (product, upper) = (PAIR[index], PAIR[index].to_ascii_uppercase());
    let given = place.dir.join(format!("turn/{product}.json"));
    fs::write(&given, r#"{"admin_name":"架空の利用者"}"#)
        .map_err(|e| format!("入力を書けない: {e}"))?;
    let mut command = Command::new(place.real(product)?);
    command
        .args([
            "init",
            "--space",
            SPACE,
            "--json",
            "--op",
            &ulid::new(),
            "--input",
        ])
        .arg(&given)
        .env_clear()
        .envs(place.env()?)
        .env(format!("{upper}_DATA"), &roots[index])
        .env(format!("{upper}_FOR"), "human")
        .current_dir(place.work())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    Ok(command)
}

/// 相手とそろって始め、答えを読む。答えは短いので、終わってから読んでも詰まらない。
fn reply(mut command: Command, gate: &Barrier, limit: Duration) -> Step<Value> {
    let failed = |e: std::io::Error| format!("init を始められない: {e}");
    gate.wait();
    let mut child = command.spawn().map_err(failed)?;
    let end = Instant::now() + limit;
    while child.try_wait().map_err(failed)?.is_none() {
        if Instant::now() >= end {
            let _ = child.kill();
            return Err("時間切れ: init が終わらない".into());
        }
        thread::sleep(Duration::from_millis(5));
    }
    let output = child.wait_with_output().map_err(failed)?;
    serde_json::from_slice(&output.stdout).map_err(|_| "init の答えを読めない".into())
}

/// 約束に合うのは、片方だけが作り、もう片方が何も残さずに断るときだけ。
#[test]
fn only_one_side_may_win() {
    let judged = |answers: [&str; 2], told, owner, files| {
        let answers = answers.map(str::to_owned);
        judge(&Turn {
            answers,
            told,
            owner,
            files,
        })
    };
    let (won, told, one) = (["created", "blocked"], [Some(0), None], [true, false]);
    assert_eq!(judged(won, told, Some(0), one), Ok(0));
    let other = judged(
        ["blocked", "created"],
        [None, Some(1)],
        Some(1),
        [false, true],
    );
    assert_eq!(other, Ok(1));
    let both = [Some(0), Some(1)];
    let wrong = [
        (
            judged(["created"; 2], both, Some(0), [true, true]),
            "「作った」が 2 つ",
        ),
        (
            judged(["blocked"; 2], [None; 2], None, [false; 2]),
            "「作った」が 0 つ",
        ),
        (judged(won, told, Some(1), one), "cosmos.toml の場所"),
        (judged(won, told, None, one), "cosmos.toml の場所"),
        (
            judged(won, told, Some(0), [true, true]),
            "負けた側が、ファイルを残した",
        ),
        (
            judged(["created", "busy"], told, Some(0), one),
            "blocked で断らない",
        ),
        (
            judged(won, [Some(1), None], Some(0), one),
            "自分の場所でない",
        ),
        (judged(won, told, Some(0), [false; 2]), "ファイルがない"),
    ];
    for (told, why) in wrong {
        assert!(told.unwrap_err().contains(why), "{why}");
    }
}
