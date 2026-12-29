//! シナリオの手順から使う道具。製品を呼び、確かめたことを残す。

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use crate::actor::list;
use crate::calls::{self, Did, Left};
use crate::fake;
use crate::gate;
use crate::http::Secret;
use crate::marks::{self, Marked};
use crate::place::{Place, pieces};
use crate::plan::{BY_PRODUCT, Fault, Plan};
use crate::process::Process;
use crate::same::{Leveler, checked_at, decoded};
use crate::settings::{Limits, Settings};
use crate::told;
use crate::ulid;
use crate::verdict::{Check, Seen};

/// 手順の結果。`Err` は、製品の誤りではなく、「試験を続けられず、何も言えない」こと。
pub type Step<T> = Result<T, String>;

const PAUSE: Duration = Duration::from_millis(5);
/// 進行役が書く記録（`desk.jsonl`）の、初めの番号。中継役の記録の番号と重ならないようにする。
const FIRST_TOLD: u64 = 1001;

/// 1つの呼び出し。
pub struct Request<'r> {
    /// 呼び出しの名前。流れの中で重ならないこと。
    pub label: &'r str,
    pub product: &'r str,
    pub args: Vec<String>,
    /// 場所の環境変数に足すもの。
    pub env: BTreeMap<String, OsString>,
    /// `--input` で渡すもの。
    pub input: Option<Value>,
    /// 標準入力に渡す短い文字列（`--match -` の、消す文字列）。引数とファイルには書かない。
    pub stdin: Option<String>,
}

struct Active {
    label: String,
    call: u64,
    process: Process,
    /// 裏で動き続けるもの。流れの終わりに止める。
    server: bool,
    ended: bool,
}

#[derive(Default)]
struct State {
    did: Did,
    active: Vec<Active>,
    checks: Vec<Check>,
    marks: Vec<Marked>,
    /// 毎回変わってよいと分かっている値。
    moving: Vec<String>,
    /// 進行役が、中継役を通さずに行ったこと。
    told: Vec<Value>,
    /// 残してはいけない値と、代わりに書く印。
    secrets: Vec<(Rc<Secret>, &'static str)>,
    /// この流れで進行役が起こす失敗。
    faults: Vec<Fault>,
    /// 凍結するフォルダ。流れの終わりに、必ず解除する。
    freezing: Vec<String>,
}

pub struct Trial<'t> {
    pub place: &'t Place,
    settings: &'t Settings,
    order: &'t [usize],
    state: RefCell<State>,
}

impl<'t> Trial<'t> {
    /// `order` は、この流れで試す順番（[`crate::order`]）。
    pub fn new(settings: &'t Settings, place: &'t Place, order: &'t [usize]) -> Trial<'t> {
        Trial {
            place,
            settings,
            order,
            state: RefCell::default(),
        }
    }

    pub fn order(&self) -> &'t [usize] {
        self.order
    }

    /// 新しいID。操作IDなどに使う。毎回変わっても、違いとみなさない。
    pub fn id(&self) -> String {
        let id = ulid::new();
        self.learn(&id);
        id
    }

    pub(crate) fn learn(&self, value: &str) {
        self.state.borrow_mut().moving.push(value.to_owned());
    }

    /// `stale_source` と `product_mismatch` の文にある、確かめた時刻だけを、毎回変わってよい値にする。
    pub fn learn_stale(&self, reply: &Value) {
        let found = list(&reply["warnings"]).filter_map(checked_at);
        found.for_each(|at| self.learn(at));
    }

    /// 飛ばした番号のように、毎回変わる番号。返事で受け取った値だけを渡す。
    ///
    /// 小さい番号は覚えない。文の中の同じ数字まで、そろえてしまうため。飛ばした番号は、2026年からの
    /// 経過秒の10倍なので、これより必ず大きい（約束の5章）。
    pub fn learn_number(&self, value: &Value) {
        if value.as_u64().is_some_and(|number| number >= 1_000_000) {
            self.learn(&value.to_string());
        }
    }

    /// 台本の印を、値に替える。次の呼び出しから効く。`None` は、印に戻す。
    pub fn mark(&self, mark: &str, value: Option<&str>) -> Step<()> {
        let calls = self.rows()?;
        let calls = calls.iter().filter_map(|row| row["call"].as_u64());
        let mut state = self.state.borrow_mut();
        let label = state.active.last().map(|last| last.label.clone());
        state.marks.push(Marked {
            mark: mark.to_owned(),
            value: value.map(str::to_owned),
            after: (calls.max().unwrap_or(0), label.unwrap_or_default()),
        });
        self.place.fill(&state.marks)
    }

    /// `call` が始まってから今までに、製品が自分から `product` を呼んだ結果（`届いた` か `止めた`）。
    /// 1回も呼んでいなければ、空。
    pub fn asked(&self, call: &Call, product: &str) -> Step<Value> {
        let (rows, state) = (self.rows()?, self.state.borrow());
        let mut found = BTreeSet::new();
        for start in rows.iter().filter(|row| row["product"] == product) {
            let number = start["call"].as_u64().unwrap_or_default();
            if number <= call.number || state.did.labels.contains_key(&number) {
                continue;
            }
            let ended = |row: &&Value| row["event"] == "end" && row["call"] == number;
            let end = rows.iter().find(ended);
            let end = end.ok_or_else(|| format!("{product} への呼び出しが終わっていない"))?;
            // 本物を呼ばなければ、終了コードがない。
            found.insert(["届いた", "止めた"][usize::from(end["exit"].is_null())]);
        }
        Ok(json!(found))
    }

    /// 製品が自分から呼んだ `product` の `op` に、中継役の故障の行が当たったことがあるか。
    pub fn faulted(&self, product: &str, op: &str) -> Step<bool> {
        let rows = self.rows()?;
        Ok(rows.iter().any(|row| {
            row["product"] == product && row["args"][0] == op && row["fault"].is_string()
        }))
    }

    /// 製品が自分から呼んだ `product` の `op` のうち、引数が `word` で始まるものがある呼び出しの数。
    /// 返すのは、呼んだ数と、成功の返事まで届いた数。
    pub fn opened(&self, product: &str, op: &str, word: &str) -> Step<(usize, usize)> {
        let rows = self.rows()?;
        let named = |row: &&Value| {
            let mut args = row["args"].as_array().into_iter().flatten();
            row["product"] == product
                && row["args"][0] == op
                && args.any(|arg| arg.as_str().is_some_and(|arg| arg.starts_with(word)))
        };
        let answered = |start: &&Value| {
            let end = |row: &Value| row["event"] == "end" && row["call"] == start["call"];
            rows.iter().any(|row| end(row) && row["exit"] == 0)
        };
        let asked: Vec<&Value> = rows.iter().filter(named).collect();
        let replied = asked.iter().filter(|start| answered(start)).count();
        Ok((asked.len(), replied))
    }

    /// 製品が自分から呼んだ `product` の `op` のうち、標準入力に `words` があって成功した呼び出しの、
    /// 返事の `data`。打ち切られて終わりの記録がないものは、入らない。
    pub fn answered(&self, product: &str, op: &str, words: &str) -> Step<Vec<Value>> {
        let rows = self.rows()?;
        let asked = |row: &&Value| row["product"] == product && row["args"][0] == op;
        let answer = |start: &Value| {
            let ended = |row: &&Value| row["event"] == "end" && row["call"] == start["call"];
            let end = rows.iter().find(ended)?;
            let said = end["exit"] == 0 && end["stdin"].as_str()?.contains(words);
            said.then(|| decoded(&end["stdout"])["data"].clone())
        };
        Ok(rows.iter().filter(asked).filter_map(answer).collect())
    }

    /// 進行役の呼び出しを除き、相手が実際に受け取った changes の返事を順に読む。
    pub fn notices(&self, product: &str) -> Step<Vec<(Value, Value)>> {
        let rows = self.rows()?;
        let state = self.state.borrow();
        let mut asked = BTreeMap::new();
        let mut seen = Vec::new();
        for row in &rows {
            let Some(n) = row["call"].as_u64() else {
                continue;
            };
            if row["product"] == product
                && row["args"][0] == "changes"
                && !state.did.labels.contains_key(&n)
            {
                asked.insert(n, row["args"].clone());
            }
            if row["event"] == "end"
                && let Some(args) = asked.remove(&n)
            {
                let out = row["sent"].get("stdout").unwrap_or(&row["stdout"]);
                seen.push((args, decoded(out)));
            }
        }
        Ok(seen)
    }

    /// WMHのDBを読めなくする。製品のプロセスが残っていれば、書かずに誤りにする。
    pub fn break_wmh(&self) -> Step<()> {
        self.quiet()?;
        self.place.break_wmh()
    }

    /// 製品のデータと控えを、両方とも失う。製品のプロセスが残っていれば、消さずに誤りにする。
    pub fn lose(&self, product: &str) -> Step<()> {
        self.quiet()?;
        self.place.lose(product)
    }

    /// 製品の鍵を取り、変更を混み合わせる（[`Place::hold`]）。製品のプロセスが残っていれば、誤りにする。
    pub fn hold(&self, product: &str) -> Step<fs::File> {
        self.quiet()?;
        self.place.hold(product)
    }

    /// 製品が書いたファイルのうち、`words` が残るもの（[`Place::holding`]）。
    pub fn holding(&self, words: &str) -> Step<Value> {
        self.quiet()?;
        Ok(json!(self.place.holding(words)?))
    }

    /// 中継役を通して、`product` を `--dry-run` でなく呼んだ回数。引数に `word` があるもの。
    pub fn relayed(&self, product: &str, word: &str) -> Step<usize> {
        let rows = self.rows()?;
        let called = |row: &&Value| {
            let has = |word: &str| list(&row["args"]).any(|one| one == word);
            row["event"] == "start" && row["product"] == product && has(word) && !has("--dry-run")
        };
        Ok(rows.iter().filter(called).count())
    }

    /// `from` から後の呼び出しのうち、返事か標準エラーに `words` が出たものの名前。
    pub fn saying(&self, from: &Call, words: &str) -> Step<Vec<String>> {
        let (rows, words) = (self.rows()?, pieces(words)?);
        let says = |row: &&Value| {
            let told = ["stdout", "stderr"].map(|key| decoded(&row[key]).to_string());
            row["call"].as_u64() >= Some(from.number)
                && told.iter().any(|text| words.is_match(text.as_bytes()))
        };
        let state = self.state.borrow();
        let label = |row: &Value| {
            let label = state.did.labels.get(&row["call"].as_u64()?);
            Some(label.map_or(BY_PRODUCT, String::as_str).to_owned())
        };
        let ends = rows.iter().filter(|row| row["event"] == "end");
        Ok(ends.filter(says).filter_map(label).collect())
    }

    /// 動いている製品がない。
    fn quiet(&self) -> Step<()> {
        let until = Instant::now() + self.settings.limits.stop();
        for one in &self.state.borrow().active {
            let left = one.process.left(until)?;
            if !left.is_empty() {
                let (label, left) = (&one.label, left.join("、"));
                return Err(format!("DBに触れる前に、「{label}」が残っている: {left}"));
            }
        }
        Ok(())
    }

    /// `folder`（場所からの相対）を、これから凍結する。手順がどこで終わっても、流れの終わりに解除する。
    pub fn will_freeze(&self, folder: &str) {
        self.state.borrow_mut().freezing.push(folder.to_owned());
    }

    pub(crate) fn limits(&self) -> Limits {
        self.settings.limits
    }

    /// 中継役を通さずに起動する。出力は、記録に書かずに受け取る。
    pub(crate) fn launch(&self, label: &str, exe: &Path, args: &[&str]) -> Step<usize> {
        self.launch_with(label, exe, args, &[])
    }

    /// 場所の環境変数に、`extra` を足して起動する。
    pub(crate) fn launch_with(
        &self,
        label: &str,
        exe: &Path,
        args: &[&str],
        extra: &[(&str, &str)],
    ) -> Step<usize> {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let mut env = self.place.env()?;
        let extra = extra
            .iter()
            .map(|(name, value)| ((*name).to_owned(), value.into()));
        env.extend(extra);
        self.place.check_roots(&env, &args)?;
        let (launcher, work) = (&self.settings.launcher, self.place.work());
        let process = Process::listen(launcher, exe, &args, &env, &work)?;
        let mut state = self.state.borrow_mut();
        let call = FIRST_TOLD + state.told.len() as u64;
        state.active.push(Active {
            label: label.to_owned(),
            call,
            process,
            server: true,
            ended: false,
        });
        Ok(state.active.len() - 1)
    }

    pub(crate) fn process<T>(&self, index: usize, act: impl FnOnce(&mut Process) -> T) -> T {
        act(&mut self.state.borrow_mut().active[index].process)
    }

    /// 終わったことを、手順で確かめた。
    pub(crate) fn stopped(&self, index: usize) {
        self.state.borrow_mut().active[index].ended = true;
    }

    /// `gate` で待たせている間に、進行役がサーバーごと落とした呼び出し。
    pub(crate) fn lost(&self, call: u64) {
        let did = &mut self.state.borrow_mut().did;
        did.killed.insert(call);
        did.held.insert(call);
    }

    pub(crate) fn keep_secret(&self, secret: Secret, mark: &'static str) -> Rc<Secret> {
        let secret = Rc::new(secret);
        let mut state = self.state.borrow_mut();
        state.secrets.push((Rc::clone(&secret), mark));
        secret
    }

    /// この呼び出しで進行役が起こす失敗の、名前と動き。
    pub(crate) fn fault(&self, label: &str) -> Option<(String, String)> {
        let state = self.state.borrow();
        let fault = state.faults.iter().find(|f| f.at.contains(&label))?;
        let act = fault.row["do"].as_str().unwrap_or_default();
        Some((fault.name().to_owned(), act.to_owned()))
    }

    /// 中継役を通さずに行ったことを、鍵を伏せて `records/desk.jsonl` に残す。`reply` が返事になる。
    pub(crate) fn tell(&self, mut row: Value) -> Step<Call> {
        let mut state = self.state.borrow_mut();
        let label = row["label"].as_str().unwrap_or_default().to_owned();
        if label.is_empty() || state.told.iter().any(|told| told["label"] == *label) {
            return Err(format!("呼び出しの名前がないか、重なる: {label}"));
        }
        let number = FIRST_TOLD + state.told.len() as u64;
        row["call"] = json!(number);
        let text = told::hidden(&row.to_string(), &state.secrets);
        let row: Value = serde_json::from_str(&text).map_err(|e| format!("記録の誤り: {e}"))?;
        let file = self.place.records().join("desk.jsonl");
        let file = fs::File::options().create(true).append(true).open(file);
        file.and_then(|mut file| writeln!(file, "{text}"))
            .map_err(|e| format!("記録を書けない: {e}"))?;
        let mut end = json!({"exit": row["status"], "stdout": row["reply"].to_string()});
        if row["dropped"] == true {
            end["sent"] = json!({"stdout": ""});
        }
        state.told.push(row);
        let name = format!("呼び出し{number}（{label}）");
        Ok(Call {
            number,
            label,
            name,
            reader: String::new(),
            end,
            ended_at: 0,
        })
    }

    /// 作業フォルダに、合図の空のファイルを置く。
    pub fn put(&self, folder: &str, name: &str) -> Step<()> {
        self.plant(&format!("work/{folder}/{name}"), "").map(drop)
    }

    /// 場所の中に、まだないファイルを置く。返すのは、その絶対パス（`/` 区切り）。
    pub fn plant(&self, name: &str, text: &str) -> Step<String> {
        self.place.plant(name, text)
    }

    /// 確かめたことを残す。`call` は、もとにした呼び出し。
    pub fn check(
        &self,
        name: &str,
        call: &Call,
        observed: impl Into<Value>,
        expected: impl Into<Value>,
    ) {
        self.state.borrow_mut().checks.push(Check {
            name: name.to_owned(),
            observed: observed.into(),
            expected: expected.into(),
            call: call.number,
            label: call.label.clone(),
        });
    }

    /// 呼んで、終わりを待つ。
    pub fn run(&self, request: Request) -> Step<Call> {
        self.start(request)?.finish()
    }

    /// 呼んで、中継役が始まりを記録するまで待つ。1つずつ始めるので、記録の番号を取り違えない。
    pub fn start(&self, request: Request) -> Step<Started<'_>> {
        self.begin(request, false)
    }

    /// 裏で動くものを起動し、用意ができるまで待つ。
    pub fn serve(&self, request: Request, ready: impl Fn(&Place) -> bool) -> Step<Started<'_>> {
        let started = self.begin(request, true)?;
        self.until(&started, "用意ができない", || Ok(ready(self.place)))?;
        Ok(started)
    }

    fn begin(&self, request: Request, server: bool) -> Step<Started<'_>> {
        let Request {
            label,
            product,
            mut args,
            env: added,
            input,
            stdin,
        } = request;
        let mut state = self.state.borrow_mut();
        let banned = |c: char| c.is_control() || "<>:\"/\\|?*".contains(c);
        if label.is_empty() || label.contains(banned) {
            return Err(format!("呼び出しの名前に使えない字がある: {label}"));
        }
        if state.active.iter().any(|a| a.label == label) {
            return Err(format!("呼び出しの名前が重なる: {label}"));
        }
        if let Some(input) = input {
            let path = self.place.dir.join("turn").join(format!("{label}.json"));
            fs::write(&path, input.to_string()).map_err(|e| format!("入力を書けない: {e}"))?;
            args.extend(["--input".to_owned(), path.to_string_lossy().into_owned()]);
        }
        let ours = |name: &str| ["WMH_", "KBP_", "ACZ_"].iter().any(|p| name.starts_with(p));
        if let Some(name) = added.keys().find(|name| !ours(name)) {
            return Err(format!("足せない環境変数: {name}"));
        }
        let mut env = self.place.env()?;
        env.extend(added);
        self.place.check_roots(&env, &args)?;
        let recorded: Map<String, Value> = env
            .iter()
            .filter(|(name, _)| ours(name))
            .map(|(name, value)| match name.as_str() {
                // 中継役は、この値を伏せて記録する。
                "ACZ_TOKEN" => (name.clone(), "[伏せた値]".into()),
                _ => (name.clone(), value.to_string_lossy().into()),
            })
            .collect();
        let (expected_args, expected_env) = (json!(args), Value::Object(recorded));

        let before = self.rows()?.len();
        let mut process = Process::start(
            &self.settings.launcher,
            &self.place.relay(product),
            &args,
            &env,
            &self.place.work(),
            stdin.as_deref(),
        )?;
        let end = Instant::now() + self.settings.limits.call();
        let call = loop {
            // 終わったかを先に見る。後に見ると、記録してすぐ終わったものを見落とす。
            let ended = process.exit()?.is_some();
            let rows = self.rows()?;
            let mine = rows[before..].iter().find(|row| {
                row["event"] == "start"
                    && row["product"] == product
                    && row["args"] == expected_args
                    && row["env"] == expected_env
            });
            if let Some(call) = mine.and_then(|row| row["call"].as_u64()) {
                break call;
            }
            if ended {
                return Err(format!("「{label}」が、中継役に記録されずに終わった"));
            }
            if Instant::now() >= end {
                return Err(format!("時間切れ: 「{label}」が始まらない"));
            }
            thread::sleep(PAUSE);
        };
        state.did.labels.insert(call, label.to_owned());
        state.active.push(Active {
            label: label.to_owned(),
            call,
            process,
            server,
            ended: false,
        });
        Ok(Started {
            trial: self,
            call,
            index: state.active.len() - 1,
        })
    }

    fn rows(&self) -> Step<Vec<Value>> {
        calls::rows(&self.place.records())
    }

    /// `started` が動いている間に、`happened` になるのを待つ。
    fn until(&self, started: &Started, what: &str, happened: impl Fn() -> Step<bool>) -> Step<()> {
        let end = Instant::now() + self.settings.limits.call();
        while !happened()? {
            let active = &mut self.state.borrow_mut().active[started.index];
            if active.process.exit()?.is_some() {
                return Err(format!("{what}: 「{}」が先に終わった", active.label));
            }
            if Instant::now() >= end {
                return Err(format!("時間切れ: {what}（{}）", active.label));
            }
            thread::sleep(PAUSE);
        }
        Ok(())
    }

    /// 手順を流し、すべてのプロセスが止まってから、見えたものをまとめる。
    pub fn play(self, plan: &Plan, guarded: bool, steps: &dyn Fn(&Trial) -> Step<()>) -> Seen {
        let mut problems = Vec::new();
        let faults = plan.faults(guarded).into_iter().filter(|f| f.by_runner());
        self.state.borrow_mut().faults = faults.cloned().collect();
        match catch_unwind(AssertUnwindSafe(|| steps(&self))) {
            Ok(Ok(())) => {}
            Ok(Err(message)) => problems.push(message),
            Err(_) => problems.push("手順の途中で、進行役が異常終了した".into()),
        }
        let stopping = self.settings.limits.stop();
        let place = self.place;
        let mut state = self.state.into_inner();
        let State {
            did,
            active,
            moving,
            marks,
            told,
            secrets,
            checks: seen,
            freezing,
            ..
        } = &mut state;
        for one in active.iter_mut().filter(|one| !one.ended) {
            let label = &one.label;
            match (one.process.exit(), one.server) {
                (Ok(None), true) => {}
                (Ok(Some(_)), true) => problems.push(format!("「{label}」が途中で終わった")),
                (Ok(_), false) => problems.push(format!("「{label}」の終わりを確かめていない")),
                (Err(message), _) => problems.push(message),
            }
            // 自分で終わったものは止めない。残した子を、下で見つけるため。
            if let Ok(None) = one.process.exit() {
                problems.extend(one.process.kill(stopping).err());
                match calls::rows(&place.records()) {
                    Ok(rows) => did.killed.extend(open(&rows)),
                    Err(message) => problems.push(message),
                }
            }
        }
        let mut leftovers = Vec::new();
        let until = Instant::now() + stopping;
        for one in active.iter() {
            match one.process.left(until) {
                Ok(left) if left.is_empty() => {}
                Ok(left) => leftovers.push(format!(
                    "「{}」（呼び出し{}）の後に {}",
                    one.label,
                    one.call,
                    left.join("、")
                )),
                Err(message) => problems.push(message),
            }
        }
        if !secrets.is_empty() {
            // サーバーの出力は、終わりまで読んでから、場所のファイルと同じように探す。
            for one in active.iter_mut() {
                let heard = one
                    .process
                    .finish(stopping)
                    .map(|(_, heard)| heard.concat());
                if heard.is_ok_and(|text| told::hidden(&text, secrets) != text) {
                    problems.push(format!("「{}」の出力に、鍵か符号が出た", one.label));
                }
            }
        }
        // 残りも止めてから読む。後から書かれた行を、見落とさないため。
        active.clear();
        // 動いているサーバーが、凍結を付け直すことがあるので、止めてから外す。
        let lifted = freezing.iter().map(|folder| place.lift(folder));
        problems.extend(lifted.filter_map(Result::err));
        if !secrets.is_empty() {
            match told::leaks(place, secrets) {
                Ok(names) if names.is_empty() => {}
                Ok(names) => problems.push(format!("鍵か符号が残った: {}", names.join("、"))),
                Err(message) => problems.push(message),
            }
        }

        let mut git = 0;
        // 版を尋ねるだけの場所には、確かめがなく、ACZのサーバーも動かさない。
        if plan.uses.contains(&"acz") && !plan.checks.is_empty() {
            let (count, found) = gate::passed(&place.dir);
            git = count;
            problems.extend(found);
            match fake::sessions(place) {
                Ok(sessions) => {
                    problems.extend(fake::clashes(&sessions));
                    moving.extend(sessions.into_keys().map(|(_, id)| id));
                }
                Err(message) => problems.push(message),
            }
        }

        // KBPは、取り込み元がなければ `git` を動かさないので、1回も通らないことは誤りにしない。
        if plan.uses.contains(&"kbp") && !plan.uses.contains(&"acz") {
            let (count, found) = gate::passed(&place.dir);
            git = count;
            problems.extend(found.into_iter().filter(|_| count > 0));
        }

        let left = Left::read(&place.dir);
        let (violations, found) = left.examine(plan, guarded, did);
        problems.extend(found);
        problems.extend(marks::mistakes(plan, guarded, marks, &left.rows));
        problems.extend(told::mistakes(plan, guarded, told));
        let mut leveler = Leveler::new(&place.dir.to_string_lossy());
        moving.iter().for_each(|value| leveler.learn(value));
        let faults = &plan.unguarded.faults;
        let screen = || {
            told::start(plan, told)
                .map(|rows| told::trace(rows, &mut leveler.clone(), plan.hurried()))
        };
        let relayed = || left.start(plan, did, leveler.clone());
        let by_runner = faults.iter().any(Fault::by_runner);
        let mut start = match (by_runner, faults.iter().any(|fault| !fault.by_runner())) {
            // 両方で外すときは、中継役の記録と画面の口の記録の、それぞれ外す前までを比べる。
            (true, true) => screen()
                .zip(relayed())
                .map(|(screen, relayed)| json!([screen, relayed])),
            (true, false) => screen(),
            (false, _) => relayed(),
        };
        let mut trace = left.trace(plan, did, &mut leveler);
        trace["desk"] = told::trace(told, &mut leveler, plan.hurried());
        let mut checks = json!(seen);
        for check in checks.as_array_mut().into_iter().flatten() {
            // 番号は、製品が自分から行う呼び出しの数で変わる。
            check["call"] = Value::Null;
        }
        leveler.find(&checks);
        trace["checks"] = leveler.value(&checks);
        let values = seen.iter_mut();
        let values = values.flat_map(|check| [&mut check.observed, &mut check.expected]);
        let mut found = false;
        for value in values.chain([&mut trace]).chain(start.as_mut()) {
            found |= told::hide(value, secrets);
        }
        if found {
            problems.push("鍵か符号が、確かめの値か記録に入った（印に替えた）".into());
        }
        for text in &mut problems {
            *text = told::hidden(text, secrets);
        }
        Seen {
            violations,
            problems,
            leftovers,
            checks: state.checks,
            marks: state.marks,
            trace,
            start,
            git,
        }
    }
}

/// 始まりだけがある呼び出し。
fn open(rows: &[Value]) -> BTreeSet<u64> {
    let of = |event: &str| -> BTreeSet<u64> {
        let rows = rows.iter().filter(|row| row["event"] == event);
        rows.filter_map(|row| row["call"].as_u64()).collect()
    };
    of("start").difference(&of("end")).copied().collect()
}

/// 始まった呼び出し。
pub struct Started<'t> {
    trial: &'t Trial<'t>,
    pub call: u64,
    index: usize,
}

impl Started<'_> {
    /// 終わりを待ち、中継役の記録を読む。
    pub fn finish(self) -> Step<Call> {
        let limits = self.trial.settings.limits;
        let mut state = self.trial.state.borrow_mut();
        let active = &mut state.active[self.index];
        let name = format!("呼び出し{}（{}）", self.call, active.label);
        let Some(exit) = active.process.wait(limits.call())? else {
            return Err(format!("時間切れ: {name}が終わらない"));
        };
        active.ended = true;
        let rows = self.trial.rows()?;
        let place = rows
            .iter()
            .position(|row| row["event"] == "end" && row["call"] == self.call)
            .ok_or_else(|| format!("{name}の、終わりの記録がない（終了コード {exit}）"))?;
        let end = rows[place].clone();
        let start = |row: &&Value| row["event"] == "start" && row["call"] == self.call;
        let start = rows.iter().find(start).unwrap_or(&Value::Null);
        let call = Call {
            number: self.call,
            label: active.label.clone(),
            name,
            reader: reader(start, &end),
            end,
            ended_at: place,
        };
        if call.exit() != Some(i64::from(exit)) {
            let recorded = call.exit();
            return Err(format!(
                "{}の終了コード {exit} が、記録 {recorded:?} と違う",
                call.name
            ));
        }
        Ok(call)
    }

    /// 台本の `gate` の行で、待ち始めるまで待つ。
    pub fn reach(&self, fault: &str) -> Step<()> {
        let what = format!("「{fault}」で待ち始めない");
        let mark = self.gate(fault, "waiting");
        self.trial.until(self, &what, || Ok(mark.exists()))
    }

    /// 待っている呼び出しを、先へ進める。
    pub fn release(&self, fault: &str) -> Step<()> {
        fs::write(self.gate(fault, "go"), "").map_err(|e| format!("合図を書けない: {e}"))
    }

    fn gate(&self, fault: &str, kind: &str) -> PathBuf {
        let records = self.trial.place.records();
        records.join(format!("gates/{fault}-{}.{kind}", self.call))
    }

    /// 強制終了する。製品が既に終わっていれば、「途中で止めた」ことにならないので、誤り。
    pub fn kill(self) -> Step<()> {
        let mut state = self.trial.state.borrow_mut();
        let State { did, active, .. } = &mut *state;
        let active = &mut active[self.index];
        if let Some(exit) = active.process.exit()? {
            let label = &active.label;
            return Err(format!(
                "止める前に「{label}」が終わっていた（終了コード {exit}）"
            ));
        }
        active.process.kill(self.trial.settings.limits.stop())?;
        active.ended = true;
        did.killed.extend(open(&self.trial.rows()?));
        Ok(())
    }
}

/// 製品が見た、読む相手。台本で替えたら、替えた後の値。引数、環境変数の順に見る。
fn reader(start: &Value, end: &Value) -> String {
    let called = &end["called"];
    let args = [&called["args"], &start["args"]];
    let args = args.into_iter().find(|args| args.is_array());
    let args: Vec<&str> = list(args.unwrap_or(&Value::Null))
        .filter_map(Value::as_str)
        .collect();
    let after = |pair: &[&str]| (pair[0] == "--for").then(|| pair[1].to_owned());
    let joined = |arg: &&str| arg.strip_prefix("--for=").map(str::to_owned);
    let name = start["product"].as_str().unwrap_or_default();
    let name = format!("{}_FOR", name.to_ascii_uppercase());
    let env = called["env"].get(&name).unwrap_or(&start["env"][&name]);
    let given = args.windows(2).find_map(after);
    let given = given.or_else(|| args.iter().find_map(joined));
    // 省いたときは、すべてのAIに送ってよいものだけが返る（約束の4章）。
    given.unwrap_or_else(|| env.as_str().unwrap_or("ai").to_owned())
}

/// 上限で省いた分も、送れずに省いた分も、続きもない。
///
/// 絞り込みを付けた一覧では、`withheld` が `null` になる（約束の1章）。人と自動処理には送れないものが
/// ないので、省いたものはない。AIには、省いたかどうかが分からない。
fn nothing_left(more: &Value, reader: &str) -> bool {
    let all = ["human", "index"].contains(&reader) && more["withheld"].is_null();
    more["limited"] == 0 && (more["withheld"] == 0 || all) && more["next"].is_null()
}

/// 終わった呼び出し。中身は、中継役の記録から読む。
pub struct Call {
    pub number: u64,
    label: String,
    name: String,
    /// 製品が見た、読む相手。
    reader: String,
    end: Value,
    /// 終わりの行の、記録の中の位置。
    pub ended_at: usize,
}

impl Call {
    /// 会話の値のファイルに記録を足したか。
    pub fn wrote_ai(&self) -> bool {
        list(&self.end["ai_added"]).next().is_some()
    }

    /// 呼ぶ側に届いた終了コード。
    pub fn exit(&self) -> Option<i64> {
        self.end["sent"]["exit"]
            .as_i64()
            .or_else(|| self.end["exit"].as_i64())
    }

    /// 呼ぶ側に届いた返事。
    pub fn reply(&self) -> Step<Value> {
        self.parse(match &self.end["sent"] {
            Value::Null => &self.end["stdout"],
            sent => &sent["stdout"],
        })
    }

    /// 呼ぶ側に届いた、標準出力と標準エラー。
    pub fn text(&self) -> String {
        let from = match &self.end["sent"] {
            Value::Null => &self.end,
            sent => sent,
        };
        ["stdout", "stderr"]
            .map(|key| decoded(&from[key]).to_string())
            .concat()
    }

    /// 製品が出した返事。台本で捨てたり替えたりする前のもの。
    pub fn real_reply(&self) -> Step<Value> {
        self.parse(&self.end["stdout"])
    }

    fn parse(&self, text: &Value) -> Step<Value> {
        serde_json::from_str(text.as_str().unwrap_or_default())
            .map_err(|_| format!("{}の返事を読めない: {text}", self.name))
    }

    /// 成功し、省かれた分も続きもない返事。
    pub fn whole(&self) -> Step<Value> {
        let reply = self.reply()?;
        if reply["ok"] != true || !nothing_left(&reply["more"], &self.reader) {
            return Err(format!(
                "{}の返事が、全部を示していない: {reply}",
                self.name
            ));
        }
        Ok(reply)
    }

    /// `links` の返事にある、`prefix` で始まる参照。
    ///
    /// 省かれた分や続きがあれば、数えずに誤りにする。二重になったものが、そこに隠れるため。
    pub fn refs(&self, prefix: &str) -> Step<BTreeSet<String>> {
        let reply = self.whole()?;
        let results = reply["data"]["results"].as_array();
        let shown = |result: &Value| result["restricted"].as_array().is_some_and(Vec::is_empty);
        let results = results
            .filter(|results| !results.is_empty() && results.iter().all(shown))
            .ok_or_else(|| format!("{}の一覧が、全部を示していない: {reply}", self.name))?;
        let items = results.iter().flat_map(|r| r["items"].as_array());
        let refs = items.flatten().filter_map(|item| item["ref"].as_str());
        let refs = refs.filter(|r| r.starts_with(prefix));
        Ok(refs.map(str::to_owned).collect())
    }

    /// 成功していることを求める。用意の呼び出しに使う。
    pub fn succeeded(self) -> Step<Call> {
        match self.reply()?["ok"].as_bool() {
            Some(true) => Ok(self),
            _ => Err(format!("{}が成功していない: {}", self.name, self.reply()?)),
        }
    }

    /// 断られていないことを求める。守りを外すと止まる呼び出しに使い、台本で止めたときは、返事がないまま返す。
    pub fn unrefused(self) -> Step<Call> {
        match self.end["sent"]["stdout"].as_str() {
            Some("") => Ok(self),
            _ => self.succeeded(),
        }
    }
}

/// 断りも、読めない返事も、止めたこととは取り違えない。
#[test]
fn only_a_stopped_call_may_have_no_reply() {
    let passes = |end: Value| {
        let (label, name, reader) = (String::new(), String::new(), String::new());
        let (number, ended_at) = (1, 0);
        let call = Call {
            number,
            label,
            name,
            reader,
            end,
            ended_at,
        };
        call.unrefused().is_ok()
    };
    assert!(passes(
        json!({"stdout": null, "sent": {"stdout": "", "exit": 98}})
    ));
    assert!(passes(json!({"stdout": r#"{"ok":true}"#})));
    assert!(!passes(json!({"stdout": r#"{"ok":false}"#})));
    assert!(!passes(json!({"stdout": ""})));
}

/// 件数が分からないことを、「ない」と読むのは、全部を読める相手だけ。
#[test]
fn an_unknown_count_is_nothing_only_for_those_who_may_read_all() {
    let start = |args: Value, reader: Value| {
        let env = json!({"WMH_FOR": reader, "KBP_FOR": "human"});
        json!({"product": "wmh", "args": args, "env": env})
    };
    let plain = |given: &str| reader(&start(json!(["changes"]), json!(given)), &json!({}));
    let person = start(json!([]), json!("human"));
    let narrowed = start(json!(["show", "--for", "ai"]), json!("human"));
    let joined = start(json!(["show", "--for=index"]), Value::Null);
    let swapped = json!({"called": {"env": {"WMH_FOR": "ai:codex"}}});
    let readers = [plain("human"), plain("ai:codex"), reader(&person, &swapped)];
    assert_eq!(readers, ["human", "ai:codex", "ai:codex"]);
    let readers = [&narrowed, &joined, &start(json!([]), Value::Null)];
    let readers = readers.map(|start| reader(start, &json!({})));
    assert_eq!(readers, ["ai", "index", "ai"]);

    let more = |withheld: Value| json!({"limited": 0, "withheld": withheld, "next": null});
    let left = |withheld, reader| nothing_left(&more(withheld), reader);
    assert!(left(Value::Null, "human") && left(Value::Null, "index"));
    assert!(!left(Value::Null, "ai:codex") && !left(Value::Null, "ai") && !left(Value::Null, ""));
    assert!(left(json!(0), "ai:codex") && !left(json!(1), "human"));
    assert!(!nothing_left(
        &json!({"limited": 1, "withheld": null, "next": null}),
        "human"
    ));
    assert!(!nothing_left(
        &json!({"limited": 0, "withheld": null, "next": "x"}),
        "human"
    ));
}
