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
use std::sync::Barrier;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::confirming;
use crate::fake::{self, FAKES};
use crate::http::{Answer, Port, Secret};
use crate::place::Place;
use crate::trial::{Call, Step, Trial};

const SERVER: &str = "acz-server";
const READY: &str = "待ち受け: ";
const PAUSE: Duration = Duration::from_millis(50);

pub struct Desk<'t> {
    t: &'t Trial<'t>,
    port: Port,
    key: Rc<Secret>,
    /// 今のサーバー。
    server: Cell<usize>,
    /// 同時に呼んだことがある。
    crowded: Cell<bool>,
}

/// 同時に呼ぶ入力。呼び出しの名前、会話、操作ID、文。
pub type Sending<'s> = (String, &'s Talk, &'s str, &'s str);

/// 1つの会話。
pub struct Talk {
    /// 作業フォルダの名前。
    pub folder: String,
    /// 会話の口（`/api/v1/threads/<ID>`）。
    pub at: String,
    /// 作業場所の番号。
    workspace: String,
}

impl Talk {
    /// 同じ作業フォルダの、番号で知った別の会話。エージェントが起動した会話など。
    pub fn other(&self, id: &str) -> Talk {
        Talk {
            folder: self.folder.clone(),
            at: format!("/api/v1/threads/{id}"),
            workspace: self.workspace.clone(),
        }
    }

    /// 会話の番号。
    pub fn id(&self) -> &str {
        self.at.rsplit('/').next().unwrap_or_default()
    }
}

fn exe(place: &Place, name: &str) -> Step<PathBuf> {
    let exe = place
        .real("acz")?
        .with_file_name(format!("{name}{EXE_SUFFIX}"));
    let found = exe.is_file().then_some(exe);
    found.ok_or_else(|| format!("ACZの写しに {name} がない。`folder` に入れて指す"))
}

/// 設定を書く。待ち受けの番号は、今空いているもの。返すものを放すまで、ほかの流れには取られない。
fn configure(place: &Place) -> Step<(TcpListener, u16)> {
    let none = |e| format!("空いている番号がない: {e}");
    let kept = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(none)?;
    let port = kept.local_addr().map_err(none)?.port();
    let mut text = format!("port = {port}\n[programs]\n");
    for (name, fake) in FAKES {
        let exe = exe(place, fake)?;
        text += &format!("{name} = {}\n", json!(exe.to_string_lossy()));
    }
    // 混んだPCで、送り先に尋ねることと検査が、間に合わずに断られないようにする。
    text += "[push]\nask_remote_seconds = 60\nwait_scan_seconds = 60\n";
    fs::write(place.dir.join("config/acz.toml"), text)
        .map_err(|e| format!("ACZの設定を書けない: {e}"))?;
    Ok((kept, port))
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
        let (kept, number) = configure(t.place)?;
        let port = Port { number, limit };
        // エージェントの環境変数に、待ち受けの番号が入る。
        t.learn(&format!("127.0.0.1:{number}"));
        run(t, "ACZのデータを作る", SERVER, &["--create"])?;
        drop(kept);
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
            crowded: Cell::new(false),
        })
    }

    /// 口を読むだけで、記録に残さない。中身の数が、混み具合で変わるものに使う。
    pub fn peek(&self, path: &str) -> Step<Value> {
        let answer = self.port.call(Some(&*self.key), "GET", path, None)?;
        match answer.status {
            200 => Ok(answer.body),
            status => Err(format!("{path} を読めない（{status}）: {}", answer.body)),
        }
    }

    /// 会話どうしが重なって進むとき。記録の番号（`seq`）が毎回変わるので、この後の返事では残さない。
    pub fn overlapping(&self) {
        self.crowded.set(true);
    }

    /// 口を1回呼ぶ。断られても、返事として返す。
    pub fn call(&self, label: &str, method: &str, path: &str, body: Option<Value>) -> Step<Call> {
        // `skip` は、呼ばずに記録だけを残す。返事がないので、`status` はない。
        if let Some((name, _)) = self.t.fault(label).filter(|(_, act)| act == "skip") {
            return self.tell(
                json!({"label": label, "method": method, "path": path, "body": body,
                                    "fault": name, "skipped": true}),
            );
        }
        let (told, given) = self.ask(label, method, path, body);
        let answer = self
            .port
            .call(Some(&*self.key), method, path, given.as_ref())?;
        self.answered(told, answer)
    }

    /// 入力を、同時に送る。記録は、渡した順に書く。
    pub fn together(&self, sendings: &[Sending]) -> Step<Vec<Call>> {
        self.crowded.set(true);
        let ask = |(label, talk, op, text): &Sending| {
            let path = format!("{}/inputs", talk.at);
            let (told, given) = self.ask(
                label,
                "POST",
                &path,
                Some(json!({"operation": op, "text": text})),
            );
            (told, path, given)
        };
        let asked: Vec<_> = sendings.iter().map(ask).collect();
        let (port, key, start) = (self.port, &*self.key, Barrier::new(asked.len()));
        let send = |(_, path, given): &(Value, String, Option<Value>)| {
            start.wait();
            port.call(Some(key), "POST", path, given.as_ref())
        };
        let send = &send;
        let answers: Vec<_> = thread::scope(|scope| {
            let begin = |one| scope.spawn(move || send(one));
            let sent: Vec<_> = asked.iter().map(begin).collect();
            sent.into_iter().map(|one| one.join()).collect()
        });
        let told = asked.into_iter().zip(answers).map(|((told, ..), answer)| {
            self.answered(told, answer.map_err(|_| "同時の呼び出しが、異常終了した")??)
        });
        told.collect()
    }

    /// 送る前の記録と、送るもの。書いた失敗は、ここで起こす。
    fn ask(
        &self,
        label: &str,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> (Value, Option<Value>) {
        let mut told = json!({"label": label, "method": method, "path": path, "body": body});
        let mut given = body;
        if let Some((name, act)) = self.t.fault(label) {
            // 起こせなかった失敗には名前を書かない。起きていないとして、無効になる。
            match (act.as_str(), &mut given) {
                // 処理が済むまで待ち、返事は記録にだけ残して、手順には渡さない。
                ("drop_reply", _) => {
                    told["fault"] = json!(name);
                    told["dropped"] = json!(true);
                }
                ("new_op", Some(given)) => {
                    given["operation"] = json!(self.t.id());
                    told["fault"] = json!(name);
                    told["called"] = given.clone();
                }
                (
                    act @ ("every_thread" | "private" | "other_reader" | "loosen" | "stay"),
                    Some(given),
                ) => {
                    match act {
                        "private" => given["audience"] = json!(act),
                        "other_reader" => given["ai"]["except"] = json!({"agy": "deny"}),
                        "loosen" => given["ai"] = json!({"all": "allow"}),
                        "stay" => given["answer"] = json!(act),
                        _ => given[act] = json!(true),
                    }
                    told["fault"] = json!(name);
                    told["called"] = given.clone();
                }
                _ => {}
            }
        }
        (told, given)
    }

    fn answered(&self, mut told: Value, answer: Answer) -> Step<Call> {
        told["status"] = json!(answer.status);
        told["reply"] = answer.body;
        self.tell(told)
    }

    /// 同時に呼んだ後は、記録の番号（`seq`）が毎回変わるので、残さない。全部の会話で1つの並びのため。
    fn tell(&self, mut told: Value) -> Step<Call> {
        if self.crowded.get() {
            unnumbered(&mut told["reply"]);
        }
        self.t.tell(told)
    }

    /// 変える口。送り直すときは、同じ操作IDと同じ中身を渡す。
    pub fn change(&self, label: &str, path: &str, op: &str, mut body: Value) -> Step<Call> {
        body["operation"] = json!(op);
        self.call(label, "POST", path, Some(body))
    }

    pub fn send(&self, label: &str, talk: &Talk, op: &str, text: &str) -> Step<Call> {
        let path = format!("{}/inputs", talk.at);
        self.change(label, &path, op, json!({ "text": text }))
    }

    /// 利用者が、会話の値を決める。画面と同じに、今の値を読んでから、見ていた値として渡す。
    pub fn value(&self, label: &str, talk: &Talk, op: &str, ai: &Value) -> Step<Call> {
        let path = format!("{}/value", talk.at);
        let seen = self.peek(&path)?["own"].clone();
        let body = json!({"operation": op, "ai": ai, "seen": seen});
        self.call(label, "PUT", &path, Some(body))
    }

    /// 台本を置いた作業場所を登録し、会話を作る。
    pub fn talk(&self, folder: &str, provider: &str, script: &[Value]) -> Step<Talk> {
        let label = format!("{folder}の台本");
        let mut told = json!({"label": label, "script": script});
        let mut script = script.to_vec();
        if let Some((name, act)) = self.t.fault(&label) {
            let done = match act.as_str() {
                "skip_ask" => fake::skip_ask(&mut script),
                "finish" => fake::finish(&mut script),
                "say_nothing" => fake::say_nothing(&mut script),
                "go_around" => fake::go_around(&mut script),
                "held" => {
                    script = crate::acz_resume::held();
                    true
                }
                _ => false,
            };
            if done {
                told["fault"] = json!(name);
            }
        }
        fake::script(self.t.place, folder, &script)?;
        self.t.tell(told)?;
        let path = self.t.place.work().join(folder);
        let path = json!({"path": path.to_string_lossy()});
        let what = format!("{folder}の作業場所を登録する");
        let workspace = self.made(&what, "/api/v1/workspaces", path)?;
        let body = json!({"workspace": workspace, "provider": provider});
        let what = format!("{folder}の会話を作る");
        self.open_talk(&what, folder, workspace, body)
    }

    /// `talk` と同じ作業場所に、会話をもう1つ作る。台本は、作業フォルダで1つ。`profile` を書かなければ、
    /// ACZの初めのもの。
    pub fn beside(
        &self,
        what: &str,
        talk: &Talk,
        provider: &str,
        profile: Option<&str>,
    ) -> Step<Talk> {
        let mut body = json!({"workspace": talk.workspace, "provider": provider});
        if let Some(profile) = profile {
            body["profile"] = json!(profile);
        }
        self.open_talk(what, &talk.folder, talk.workspace.clone(), body)
    }

    /// 権限だけを決めたProfileを作り、番号を返す。
    pub fn profile(&self, name: &str, permissions: Value) -> Step<String> {
        let body = json!({"name": name, "permissions": permissions});
        self.made(
            &format!("Profile「{name}」を作る"),
            "/api/v1/profiles",
            body,
        )
    }

    fn open_talk(&self, what: &str, folder: &str, workspace: String, body: Value) -> Step<Talk> {
        let id = self.made(what, "/api/v1/threads", body)?;
        let (folder, at) = (folder.to_owned(), format!("/api/v1/threads/{id}"));
        Ok(Talk {
            folder,
            at,
            workspace,
        })
    }

    /// 作って、番号を返す。
    fn made(&self, label: &str, path: &str, body: Value) -> Step<String> {
        let reply = fine(&self.change(label, path, &self.t.id(), body)?)?;
        let made = reply["items"][0]["ref"].as_str();
        let id = made.and_then(|made| made.rsplit_once('/'));
        let id = id.ok_or_else(|| format!("{label}の参照がない: {reply}"))?;
        // 会話の番号は、つないだ製品の呼び出しで、パスの中にも出る。
        self.t.learn(id.1);
        Ok(id.1.to_owned())
    }

    /// `ready` になるまで読む。回数は毎回変わるので、最後の1回だけを記録する。
    pub fn until(&self, label: &str, path: &str, ready: impl Fn(&Value) -> bool) -> Step<Call> {
        self.until_within(self.port.limit, label, path, ready)
    }

    /// [`Self::until`] と同じに待つが、読んだ中身は記録に残さない。待っている間の中身が、混み具合で変わる
    /// ときに使う。
    pub fn settled(&self, label: &str, path: &str, ready: impl Fn(&Value) -> bool) -> Step<()> {
        let read = || {
            let answer = self.port.call(Some(&*self.key), "GET", path, None)?;
            let told = json!({"label": label, "path": path, "status": answer.status});
            Ok((answer.status == 200 && ready(&answer.body), told))
        };
        self.poll(self.port.limit, label, read).map(drop)
    }

    fn until_within(
        &self,
        limit: Duration,
        label: &str,
        path: &str,
        ready: impl Fn(&Value) -> bool,
    ) -> Step<Call> {
        let read = || {
            let answer = self.port.call(Some(&*self.key), "GET", path, None)?;
            let told = json!({"label": label, "path": path, "status": answer.status,
                              "reply": answer.body});
            Ok((answer.status == 200 && ready(&told["reply"]), told))
        };
        self.poll(limit, label, read)
    }

    /// 凍結や解除などの、長くかかる仕事が、1つも残らなくなるまで待つ。返すのは、初めの1つの結果。
    ///
    /// 途中で打ち切ると、凍結したものが残るので、待つ上限を長くする。
    pub fn worked(&self, label: &str) -> Step<Value> {
        let done = |now: &Value| {
            let mut works = now["works"].as_array().into_iter().flatten();
            works.all(|work| work["state"] != "running")
        };
        let long = self.port.limit * 5;
        let call = self.until_within(long, label, "/api/v1/works", done)?;
        Ok(call.reply()?["works"][0]["result"].clone())
    }

    /// 応答が終わり、待っている入力もなくなるまで待つ（ACZの `crates/server/README.md`）。
    pub fn ended(&self, label: &str, talk: &Talk) -> Step<Call> {
        self.until(label, &talk.at, idle)
    }

    /// 文を送り、届いて応答が終わるのを待つ。`ready` でなければ、同じ文を送り直し、確認待ちで止まれば
    /// そこで戻る。何回要るかは混み具合で変わるので、記録に残さない。混雑が続く間は、間を延ばして、
    /// 呼び出し1回の上限の時間まで続ける。
    ///
    /// 準備の間も、会話の行は待ちも送信中も示さないので、偽のプロバイダに届いたことまで見る。
    pub fn say(
        &self,
        label: &str,
        talk: &Talk,
        text: &str,
        ready: impl Fn() -> Step<bool>,
    ) -> Step<()> {
        let call = |method, path: &str, body: Option<&Value>| {
            self.port.call(Some(&*self.key), method, path, body)
        };
        let arrived = || -> Step<usize> {
            let inputs = fake::by_provider(self.t.place, &talk.folder)?;
            let texts = inputs.as_object().into_iter().flatten();
            let texts = texts.flat_map(|(_, texts)| list(texts));
            Ok(texts
                .filter(|one| one.as_str().is_some_and(|one| one.contains(text)))
                .count())
        };
        let last = Instant::now() + self.port.limit;
        let mut tried = 0;
        loop {
            tried += 1;
            let before = arrived()?;
            let body = json!({"operation": self.t.id(), "text": text});
            call("POST", &format!("{}/inputs", talk.at), Some(&body))?;
            let end = Instant::now() + self.port.limit;
            let held = loop {
                // 届いたかを先に見る。後で見ると、届く前の行を、終わった後とみなす。
                let there = arrived()? > before;
                let now = call("GET", &talk.at, None)?.body;
                if confirming(&now) || (there && idle(&now)) {
                    break confirming(&now);
                }
                if Instant::now() >= end {
                    return Err(format!("時間切れ: 「{label}」の応答が終わらない"));
                }
                thread::sleep(PAUSE);
            };
            if held || ready()? {
                return Ok(());
            }
            if Instant::now() >= last {
                return Err(format!("「{label}」にならないまま、{tried}回送った"));
            }
            thread::sleep(Duration::from_secs(tried.min(10)));
        }
    }

    /// 偽のプロバイダが受け取ったものと、`acz` で読んだものにある目印（[`fake::marks`]）。
    pub fn marks(&self, label: &str, talk: &Talk) -> Step<Call> {
        self.fake(label, talk, fake::marks, |_| true)
    }

    /// 偽のプロバイダに届いた入力が、`ready` になるまで待つ。
    pub fn heard(&self, label: &str, talk: &Talk, ready: impl Fn(&Value) -> bool) -> Step<Call> {
        self.fake(label, talk, fake::inputs, ready)
    }

    /// [`Desk::heard`] を、プロバイダごとに分けたもの。同じ作業場所の会話を、プロバイダで見分ける。
    ///
    /// 依頼や返信の囲みの終わりには、毎回変わる番号があるので、覚えておく。
    pub fn got(&self, label: &str, talk: &Talk, ready: impl Fn(&Value) -> bool) -> Step<Call> {
        let call = self.fake(label, talk, fake::by_provider, ready)?;
        let got = call.reply()?;
        fake::end_marks(&got)
            .iter()
            .for_each(|mark| self.t.learn(mark));
        Ok(call)
    }

    /// 偽のプロバイダが動かしたコマンドが、`ready` になるまで待つ。
    pub fn ran(&self, label: &str, talk: &Talk, ready: impl Fn(&Value) -> bool) -> Step<Call> {
        self.fake(label, talk, fake::commands, ready)
    }

    /// 偽のプロバイダの記録を `of` で読み、`ready` になるまで待つ。
    pub fn fake(
        &self,
        label: &str,
        talk: &Talk,
        of: fn(&Place, &str) -> Step<Value>,
        ready: impl Fn(&Value) -> bool,
    ) -> Step<Call> {
        let read = || {
            let found = of(self.t.place, &talk.folder)?;
            let ready = ready(&found);
            Ok((
                ready,
                json!({"label": label, "read": &talk.folder, "reply": found}),
            ))
        };
        self.poll(self.port.limit, label, read)
    }

    fn poll(
        &self,
        limit: Duration,
        label: &str,
        read: impl Fn() -> Step<(bool, Value)>,
    ) -> Step<Call> {
        let end = Instant::now() + limit;
        loop {
            let (ready, told) = read()?;
            if ready {
                return self.tell(told);
            }
            if self
                .t
                .process(self.server.get(), |one| one.exit())?
                .is_some()
            {
                return Err(format!("「{label}」を待つ間に、ACZが終わった"));
            }
            if Instant::now() >= end {
                return Err(format!(
                    "時間切れ: 「{label}」にならない: {}",
                    told["reply"]
                ));
            }
            thread::sleep(PAUSE);
        }
    }

    /// サーバーだけを強制終了する。偽のプロバイダは、自分で止まるはず（ACZ-10）。
    pub fn kill(&self) -> Step<()> {
        let limit = self.t.limits().stop();
        let left = self
            .t
            .process(self.server.get(), |one| one.kill_only(limit))?;
        self.t.stopped(self.server.get());
        if left.is_empty() {
            return Ok(());
        }
        Err(format!(
            "サーバーを強制終了した後に残ったもの: {}",
            left.join("、")
        ))
    }

    /// 中継役が `fault` の `gate` の行で製品の呼び出しを待たせたら、強制終了する。待たせていた呼び出しは、
    /// サーバーと一緒に終わる。
    pub fn kill_waiting(&self, fault: &str) -> Step<()> {
        let gates = self.t.place.records().join("gates");
        let head = format!("{fault}-");
        let end = Instant::now() + self.t.limits().call();
        let call = loop {
            let files = fs::read_dir(&gates).into_iter().flatten().flatten();
            let mut found = files.filter_map(|one| {
                let name = one.file_name().into_string().ok()?;
                name.strip_prefix(&head)?
                    .strip_suffix(".waiting")?
                    .parse()
                    .ok()
            });
            if let Some(call) = found.next() {
                break call;
            }
            if Instant::now() >= end {
                return Err(format!("時間切れ: 「{fault}」で待ち始めない"));
            }
            thread::sleep(Duration::from_millis(20));
        };
        self.kill()?;
        self.t.lost(call);
        Ok(())
    }

    /// 同じデータと設定で、始め直す。鍵は、そのまま使える。
    pub fn restart(&self, label: &str) -> Step<()> {
        self.server.set(start(self.t, label, self.port.number)?);
        Ok(())
    }
}

fn unnumbered(reply: &mut Value) {
    match reply {
        Value::Array(items) => items.iter_mut().for_each(unnumbered),
        Value::Object(map) => {
            map.retain(|key, _| key != "seq");
            // 応答の途中のTurnのモデルは、プロバイダの知らせが届くまで `null`。
            if map.contains_key("utterances") && map.get("state") == Some(&json!("sent")) {
                map.remove("model");
            }
            map.values_mut().for_each(unnumbered);
        }
        _ => {}
    }
}

/// 会話の行が、応答が終わり、待っている入力もない形か。
pub fn idle(now: &Value) -> bool {
    let link = now["link"].is_null() || now["link"]["now"] == "idle";
    now["sent"].is_null() && now["waiting"] == 0 && link
}

/// 受けられた返事の中身。断られていれば、続けられない。
pub fn fine(call: &Call) -> Step<Value> {
    let reply = call.reply()?;
    let good = call.exit() == Some(200);
    good.then(|| reply.clone())
        .ok_or_else(|| format!("断られた（{:?}）: {reply}", call.exit()))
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

/// 読む相手 `reader` の環境から、`acz open --print` を動かす。約束の一覧にない操作は中継役を通せないので、
/// 直に起動する。返事は、リンクが出たかと、標準エラーの初めの記号。リンクの符号は、記録に残さない。
pub(crate) fn open_as(t: &Trial, label: &str, reader: &str) -> Step<Call> {
    only_fakes(t.place)?;
    let args = ["open", "--print"];
    let program = exe(t.place, "acz")?;
    let index = t.launch_with(label, &program, &args, &[("ACZ_FOR", reader)])?;
    let limit = t.limits().call();
    let (exit, heard) = t.process(index, |one| one.finish(limit))?;
    t.stopped(index);
    let linked = heard[0].contains("#open=");
    let refusal = heard[1].split(':').next().unwrap_or_default().trim();
    let reply = json!({"linked": linked, "refusal": refusal});
    t.tell(json!({"label": label, "run": "acz", "args": args, "status": exit, "reply": reply}))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// 3つのうち1つでも、偽のものでなければ動かさない。書いていないと、本物が `PATH` から見つかる。
    #[test]
    fn a_real_provider_is_never_started() {
        let dir = std::env::temp_dir().join(format!("igk-desk-{}", std::process::id()));
        for name in ["real", "relay", "config", "work"] {
            fs::create_dir_all(dir.join(name)).unwrap();
        }
        let place = Place { dir: dir.clone() };
        let real = dir.join(format!("real/acz{EXE_SUFFIX}"));
        let relay = json!({"real": {"acz": real}}).to_string();
        fs::write(dir.join("relay/relay.json"), relay).unwrap();
        assert!(configure(&place).unwrap_err().contains("fake-claude"));
        for (_, fake) in FAKES {
            fs::write(exe_at(&place, fake), "").unwrap();
        }
        configure(&place).unwrap();
        assert_eq!(only_fakes(&place), Ok(()));
        let config = dir.join("config/acz.toml");
        let good = fs::read_to_string(&config).unwrap();
        for (name, fake) in FAKES {
            let line = good.lines().find(|line| line.starts_with(name)).unwrap();
            for other in [
                "",
                &format!("{name} = \"{name}\""),
                &line.replace(fake, name),
            ] {
                fs::write(&config, good.replace(line, other)).unwrap();
                assert!(only_fakes(&place).unwrap_err().contains(name), "{other}");
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_the_numbers_shared_by_all_talks_are_dropped() {
        let sent = |state: &str| json!({"state": state, "model": "m", "utterances": []});
        let mut turns = json!([sent("sent"), sent("completed")]);
        unnumbered(&mut turns);
        assert_eq!(
            (turns[0].get("model"), &turns[1]["model"]),
            (None, &json!("m"))
        );
        let mut reply = json!({"rev": 7, "events": [{"seq": 3, "turn": 1, "text": "rev"}]});
        unnumbered(&mut reply);
        assert_eq!(
            reply,
            json!({"rev": 7, "events": [{"turn": 1, "text": "rev"}]})
        );
    }

    fn exe_at(place: &Place, name: &str) -> PathBuf {
        place.dir.join(format!("real/{name}{EXE_SUFFIX}"))
    }
}
