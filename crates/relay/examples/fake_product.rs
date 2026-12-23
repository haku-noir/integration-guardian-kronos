//! 中継役の試験で、本物の製品の代わりをする。最初の引数で、振る舞いを選ぶ。
//! ファイルは、作業フォルダに置く。

use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;

fn main() -> io::Result<ExitCode> {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut out = io::stdout().lock();
    let mut err = io::stderr().lock();
    let mode = args.first().map(String::as_str).unwrap_or_default();
    if mode != "child" {
        fs::write("called", "")?;
    }
    match mode {
        // 受け取ったものを、そのまま返す。
        "echo" => {
            writeln!(out, "{args:?}\n{}", env::current_dir()?.display())?;
            writeln!(out, "{:?}", env::var("WMH_NOTE"))?;
            io::copy(&mut io::stdin(), &mut out)?;
            err.write_all(b"\xff\xfe err")?;
            return Ok(ExitCode::from(7));
        }
        // 読む前に大きな出力を出し、その後で、入力をそのまま返す。
        "big" => {
            let size = 10 * 1024 * 1024;
            out.write_all(&vec![b'a'; size])?;
            out.flush()?;
            io::copy(&mut io::stdin(), &mut out)?;
            err.write_all(&vec![b'e'; size])?;
        }
        "gate" => {
            writeln!(err, "op: 01QAP8QZ005JY9NP39HYAA8SAG")?;
            wait_for("go")?;
            writeln!(out, "done")?;
        }
        // 同じ `--op` は1回だけ受け付ける、変更の操作。受け付けた順を `accepted.log` に残す。
        "capture" => {
            let op = args.iter().position(|a| a == "--op");
            let op = op
                .and_then(|i| args.get(i + 1))
                .cloned()
                .unwrap_or_default();
            let mut accepted = OpenOptions::new()
                .create(true)
                .read(true)
                .append(true)
                .open("accepted.log")?;
            accepted.lock()?;
            let mut known = String::new();
            accepted.read_to_string(&mut known)?;
            if !known.lines().any(|line| line == op) {
                writeln!(accepted, "{op}")?;
            }
            // 受け取ったもの。`--input` は、指す中身を読む。
            let input = match args.iter().position(|a| a == "--input") {
                Some(i) if args[i + 1] == "-" => Some(io::read_to_string(io::stdin())?),
                Some(i) => Some(fs::read_to_string(&args[i + 1])?),
                None => None,
            };
            let seen = json!({
                "args": args,
                "for": env::var("KBP_FOR").ok(),
                "token": env::var("ACZ_TOKEN").ok(),
                "input": input,
            });
            fs::write("seen.json", seen.to_string())?;
            writeln!(err, "op: {op}")?;
            writeln!(out, "accepted {op}")?;
        }
        // 作業フォルダの `reply.json` を返事にする。
        "version" | "show" => out.write_all(&fs::read("reply.json")?)?,
        // 指定のファイルを返事にする。
        "reply" => {
            out.write_all(&fs::read(&args[1])?)?;
            return Ok(ExitCode::from(args[2].parse::<u8>().unwrap_or(1)));
        }
        // 1行だけ読んで返し、残りを読まずに終わる。
        "first" => {
            let mut line = String::new();
            io::stdin().read_line(&mut line)?;
            out.write_all(line.as_bytes())?;
        }
        // 書けなくなるまで書き続ける。
        "flood" => {
            for _ in 0..1000 {
                let chunk = [b'f'; 65536];
                if out.write_all(&chunk).and_then(|()| out.flush()).is_err() {
                    fs::write("broken", "")?;
                    return Ok(ExitCode::from(9));
                }
            }
        }
        // 会話の値のファイルを作り直す。
        "rewrite" => {
            let value = env::var("WMH_AI").unwrap_or_default();
            fs::write(value.trim_start_matches('@'), "new 1\nnew 2\n")?;
        }
        // 秘密を、出力と会話の値のファイルに出す。
        "token" => {
            let token = env::var("ACZ_TOKEN").unwrap_or_default();
            writeln!(out, "{token} http://127.0.0.1:1/#open=ticket-123")?;
            writeln!(err, "{token}")?;
            if let Ok(value) = env::var("WMH_AI") {
                let path = value.trim_start_matches('@');
                let mut file = OpenOptions::new().append(true).open(path)?;
                writeln!(file, "added {token}")?;
            }
        }
        // 子と一緒に、止められるまで鍵を持ち続ける。
        "hang" => {
            spawn_child(&["hold", "child"])?;
            hold("real")?;
        }
        // 裏に子を残して、すぐ終わる。子の出力は null にするが、Windowsでは出力のパイプの
        // ハンドルも子に渡るので、子が終わるまで、パイプは閉じない。
        "leave" => {
            spawn_child(&["later"])?;
            wait_for("later.ready")?;
            writeln!(out, "left")?;
        }
        "child" if args[1] == "later" => {
            fs::write("later.ready", "")?;
            wait_for("go")?;
            fs::write("survived", "")?;
        }
        "child" => hold(&args[2])?,
        _ => {}
    }
    Ok(ExitCode::SUCCESS)
}

fn spawn_child(args: &[&str]) -> io::Result<()> {
    Command::new(env::current_exe()?)
        .arg("child")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

fn hold(name: &str) -> io::Result<()> {
    let file = File::create(format!("{name}.lock"))?;
    file.lock()?;
    fs::write(format!("{name}.ready"), "")?;
    // 試験が失敗しても、残り続けないように、上限を置く。
    thread::sleep(Duration::from_secs(120));
    Ok(())
}

fn wait_for(name: &str) -> io::Result<()> {
    let limit = Instant::now() + Duration::from_secs(60);
    while !Path::new(name).exists() {
        if Instant::now() > limit {
            return Err(io::Error::other("合図が来ない"));
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}
