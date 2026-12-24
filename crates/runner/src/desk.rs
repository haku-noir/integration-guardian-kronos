//! ACZのサーバーを動かし、画面が使う口で操作する。
//!
//! 開く手順（作る、起動、リンク、鍵）は [`Desk::open`] だけに置く。サーバーと `acz open` は、中継役を
//! 通さない。中継役は、記録の中の符号を伏せるので、鍵に替えられないため。

use std::cell::Cell;
use std::env::consts::EXE_SUFFIX;
use std::fs;
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::fake::FAKES;
use crate::http::{Port, Secret};
use crate::place::Place;
use crate::trial::{Call, Step, Trial};

const SERVER: &str = "acz-server-desk";
const READY: &str = "待ち受け: ";
const PAUSE: Duration = Duration::from_millis(50);

pub struct Desk<'t> {
    t: &'t Trial<'t>,
    port: Port,
    key: Rc<Secret>,
    /// 今のサーバー。
    server: Cell<usize>,
}

fn exe(place: &Place, name: &str) -> Step<PathBuf> {
    let exe = place
        .real("acz")?
        .with_file_name(format!("{name}{EXE_SUFFIX}"));
    let found = exe.is_file().then_some(exe);
    found.ok_or_else(|| format!("ACZの写しに {name} がない。`folder` に入れて指す"))
}

/// 設定を書く。待ち受けの番号は、今空いているもの。
fn configure(place: &Place) -> Step<u16> {
    let free = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).and_then(|one| one.local_addr());
    let port = free
        .map_err(|e| format!("空いている番号がない: {e}"))?
        .port();
    let mut text = format!("port = {port}\n[programs]\n");
    for (name, fake) in FAKES {
        let exe = exe(place, fake)?;
        text += &format!("{name} = {}\n", json!(exe.to_string_lossy()));
    }
    fs::write(place.dir.join("config/acz.toml"), text)
        .map_err(|e| format!("ACZの設定を書けない: {e}"))?;
    Ok(port)
}

/// 本物のプロバイダを、起動し得ない設定か。サーバーを動かす前に、毎回見る。
fn only_fakes(place: &Place) -> Step<()> {
    let text = place.read_file(&place.dir.join("config/acz.toml"))?;
    let given: toml::Table = toml::from_str(&String::from_utf8_lossy(&text))
        .map_err(|_| "ACZの設定を、TOMLとして読めない")?;
    for (name, fake) in FAKES {
        let program = given.get("programs").and_then(|all| all.get(name));
        if program.and_then(|one| one.as_str()) != exe(place, fake)?.to_str() {
            return Err(format!(
                "ACZの設定で、{name} が偽のプロバイダになっていない"
            ));
        }
    }
    Ok(())
}

impl<'t> Desk<'t> {
    /// データを作り、起動し、画面を開いて鍵を受け取る。
    pub fn open(t: &'t Trial<'t>) -> Step<Desk<'t>> {
        let limit = t.limits().call();
        let number = configure(t.place)?;
        let port = Port { number, limit };
        run(t, "ACZのデータを作る", SERVER, &["--create"])?;
        let server = Cell::new(start(t, "ACZを起動する", number)?);
        let (link, noise) = run(t, "リンクを作る", "acz", &["open", "--print"])?;
        let code = link.trim().split_once("#open=").map(|(_, code)| code);
        let code = Secret::new(code.ok_or("リンクに、符号がない")?)?;
        if code.is_in(noise.as_bytes()) {
            return Err("標準エラーに、リンクの符号が出た".into());
        }
        let code = t.keep_secret(code, "<符号>");
        let (answer, key) = port.exchange(&code, "IGK")?;
        let key = t.keep_secret(key, "<鍵>");
        t.tell(json!({"label": "鍵に替える", "path": "/api/v1/browsers",
                      "status": answer.status, "reply": answer.body}))?;
        Ok(Desk {
            t,
            port,
            key,
            server,
        })
    }

    /// 口を1回呼ぶ。断られても、返事として返す。
    pub fn call(&self, label: &str, method: &str, path: &str, body: Option<Value>) -> Step<Call> {
        let answer = self
            .port
            .call(Some(&*self.key), method, path, body.as_ref())?;
        self.t.tell(
            json!({"label": label, "method": method, "path": path, "body": body,
                           "status": answer.status, "reply": answer.body}),
        )
    }

    /// サーバーだけを強制終了する。偽のプロバイダは、自分で止まるはず（ACZ-10）。
    pub fn kill(&self) -> Step<()> {
        let (image, limit) = (format!("{SERVER}{EXE_SUFFIX}"), self.t.limits().stop());
        let left = self
            .t
            .process(self.server.get(), |one| one.kill_only(&image, limit))?;
        self.t.stopped(self.server.get());
        if left.is_empty() {
            return Ok(());
        }
        Err(format!(
            "サーバーを強制終了した後に残ったもの: {}",
            left.join("、")
        ))
    }
}

/// 終わりまで動かし、標準出力と標準エラーを返す。符号が出るので、記録には終了コードだけを残す。
fn run(t: &Trial, label: &str, name: &str, args: &[&str]) -> Step<(String, String)> {
    only_fakes(t.place)?;
    let index = t.launch(label, &exe(t.place, name)?, args)?;
    let limit = t.limits().call();
    let (exit, heard) = t.process(index, |one| one.finish(limit))?;
    t.stopped(index);
    t.tell(json!({"label": label, "run": name, "args": args, "status": exit, "reply": null}))?;
    if exit != 0 {
        return Err(format!(
            "「{label}」が失敗した（{exit}）: {}",
            heard[1].trim()
        ));
    }
    let [out, noise] = <[String; 2]>::try_from(heard).map_err(|_| "出力を受け取っていない")?;
    Ok((out, noise))
}

/// サーバーを起動し、待ち受けるまで待つ。
fn start(t: &Trial, label: &str, port: u16) -> Step<usize> {
    only_fakes(t.place)?;
    let index = t.launch(label, &exe(t.place, SERVER)?, &[])?;
    let end = Instant::now() + t.limits().call();
    let ready = format!("{READY}http://127.0.0.1:{port}");
    loop {
        let (exit, heard) = t.process(index, |one| (one.exit(), one.heard().concat()));
        if heard.lines().any(|line| line.trim_end() == ready) {
            t.tell(
                json!({"label": label, "run": SERVER, "args": [], "status": null,
                          "reply": null}),
            )?;
            return Ok(index);
        }
        if exit?.is_some() || Instant::now() >= end {
            return Err(format!("「{label}」の用意ができない: {}", heard.trim()));
        }
        thread::sleep(PAUSE);
    }
}
