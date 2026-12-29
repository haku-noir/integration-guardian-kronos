//! ACZの会話がWMHとKBPに出したものを利用者が決め、決まったことが会話に届くのを見るシナリオの部品。
//!
//! 届く先と中身は、ACZの `docs/DETAIL.md` の11章「変化を入力にする」。

use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_linked::link;
use crate::desk::{Desk, Talk, fine};
use crate::letters::{launch, turn};
use crate::scenarios::Stage;
use crate::trial::{Step, Trial};

/// 届いた文の中で見る言葉。何が決まったかと、選んだ番号やわけの目印。
const WORDS: &str =
    "確定 採用 差し戻 却下 受け入れ 残っていない 目印甲二 目印丙二 目印丁二 目印参 目印肆 目印伍";

pub struct Deciding<'t> {
    pub t: &'t Trial<'t>,
    pub stage: Stage<'t>,
    pub desk: Desk<'t>,
    talks: Vec<(&'static str, Talk)>,
    /// 版のない参照と、その呼び名。
    pub names: Vec<(String, &'static str)>,
}

/// エージェントが会話の中で動かすコマンド。
pub fn cli(product: &str, words: &[&str]) -> Value {
    let mut argv = vec![product];
    argv.extend(words);
    argv.push("--json");
    json!({"do": "run", "argv": argv})
}

/// 会話が、`mark` の問いを出すコマンド。
pub fn asking(mark: &str) -> Value {
    let input = format!("問い{mark}.json");
    cli("wmh", &["question", "ask", "--input", &input])
}

fn unversioned(reference: &str) -> &str {
    reference.split('@').next().unwrap_or(reference)
}

impl<'t> Deciding<'t> {
    /// 3製品をつなぎ、会話ごとに1回目の応答を済ませる。`works` は、呼び名と、2回目の応答で動かすもの。
    pub fn open(t: &'t Trial<'t>, works: &[(&'static str, Vec<Value>)]) -> Step<Self> {
        let stage = Stage::new(t, true)?;
        let (desk, linked) = link(t, &stage)?;
        for call in &linked {
            fine(call)?;
        }
        let mut talks = vec![];
        for (name, work) in works {
            // 始め直すたびに、CLIは起動し直る。後の起動では、何もしない。
            let mut script = launch(1, &[turn(&[]), turn(work)]);
            script.extend((2..6).flat_map(|n| launch(n, &[])));
            let talk = desk.talk(name, "claude", &script)?;
            talks.push((*name, talk));
        }
        let names = Vec::new();
        let deciding = Deciding {
            t,
            stage,
            desk,
            talks,
            names,
        };
        deciding.say("始め")?;
        Ok(deciding)
    }

    pub fn talk(&self, name: &str) -> Step<&Talk> {
        let found = self.talks.iter().find(|(of, _)| *of == name);
        found
            .map(|(_, talk)| talk)
            .ok_or_else(|| format!("会話がない: {name}"))
    }

    /// どの会話にも文を送り、応答が終わるのを待つ。
    pub fn say(&self, what: &str) -> Step<()> {
        for (name, talk) in &self.talks {
            let text = format!("架空の{what}");
            let label = format!("{name}に{what}を送る");
            fine(&self.desk.send(&label, talk, &self.t.id(), &text)?)?;
            self.desk.ended(&format!("{name}の{what}の終わり"), talk)?;
        }
        Ok(())
    }

    /// 2回続けて落ちた後の会話は、起動後の確認待ちで止まる。止まっていれば、利用者が外す。
    pub fn release(&self, when: &str) -> Step<()> {
        for (name, talk) in &self.talks {
            let now = self.desk.peek(&talk.at)?;
            if list(&now["holds"]).any(|hold| hold["reason"] == "recovery") {
                let (at, body) = (
                    format!("{}/release", talk.at),
                    json!({"reason": "recovery"}),
                );
                let label = format!("{when}、{name}の止めを外す");
                fine(&self.desk.change(&label, &at, &self.t.id(), body)?)?;
            }
        }
        Ok(())
    }

    /// `name` の会話に、[`asking`] のコマンドが読むファイルを置く。
    pub fn question(t: &Trial, admin: &str, name: &str, mark: &str) -> Step<()> {
        let options: Vec<Value> = ["一", "二"]
            .iter()
            .map(|n| json!({ "label": format!("目印{mark}{n}") }))
            .collect();
        let input = json!({"kind": "decide", "to": admin, "title": format!("架空の問い{mark}"),
                           "text": "架空の本文", "options": options});
        t.plant(&format!("work/{name}/問い{mark}.json"), &input.to_string())
            .map(drop)
    }

    /// `name` の会話が動かしたコマンドの返事の、初めの1件。`count` 件そろうまで待つ。
    pub fn made(&self, name: &str, count: usize) -> Step<Vec<Value>> {
        let ready = |done: &Value| list(done).count() >= count;
        let label = format!("{name}が出したもの");
        let done = self.desk.ran(&label, self.talk(name)?, ready)?.reply()?;
        Ok(list(&done)
            .map(|one| one["reply"]["data"]["items"][0].clone())
            .collect())
    }

    pub fn named(&mut self, item: &Value, name: &'static str) -> Step<String> {
        let found = item["ref"].as_str();
        let found = found.ok_or_else(|| format!("{name}の参照がない: {item}"))?;
        let found = unversioned(found).to_owned();
        self.names.push((found.clone(), name));
        Ok(found)
    }

    /// 利用者が読んだ、初めの1件。
    pub fn shown(&self, product: &'static str, label: &str, on: &str) -> Step<Value> {
        let ask = self.stage.person.ask(product, label, &["show", on]);
        let reply = ask.run()?.succeeded()?.reply()?;
        Ok(reply["data"]["items"][0].clone())
    }

    /// 利用者が決めるか、変える。
    pub fn decide(
        &self,
        product: &'static str,
        label: &str,
        words: &[&str],
        input: Value,
    ) -> Step<()> {
        let ask = self.stage.person.ask(product, label, words);
        ask.op(&self.t.id()).input(input).run()?.succeeded()?;
        Ok(())
    }

    /// 問いを、2番目で確定する。
    pub fn conclude(&self, label: &str, on: &str) -> Step<()> {
        let rev = self.shown("wmh", &format!("{label}の前に開く"), on)?["rev"].to_string();
        let words = ["question", "conclude", on, "--expect", &rev];
        self.decide("wmh", label, &words, json!({"choice": 2}))
    }

    /// 会話ごとに、届いた知らせ。1件は、指す対象の呼び名と、本文にある言葉。
    pub fn delivered(&self) -> Step<Value> {
        let mut all = serde_json::Map::new();
        for (name, talk) in &self.talks {
            let turns = self.desk.peek(&format!("{}/turns", talk.at))?;
            let inputs = list(&turns["turns"]).flat_map(|turn| list(&turn["inputs"]));
            let told = inputs.filter(|one| matches!(one["kind"].as_str(), Some("wmh" | "kbp")));
            let mut found: Vec<Value> = told
                .map(|one| {
                    let body = one["body"].as_str().unwrap_or_default();
                    let about = self.names.iter().filter(|(on, _)| body.contains(on));
                    let about: Vec<&str> = about.map(|(_, name)| *name).collect();
                    let words = WORDS.split(' ').filter(|word| body.contains(word));
                    json!([about, words.collect::<Vec<_>>()])
                })
                .collect();
            found.sort_by_cached_key(Value::to_string);
            all.insert((*name).to_owned(), json!(found));
        }
        Ok(Value::Object(all))
    }

    /// 利用者への知らせのうち、`kinds` のもの。1件は、会話の呼び名、種類、対象の呼び名。
    pub fn notices(&self, kinds: &[&str]) -> Step<Value> {
        let notices = self.desk.peek("/api/v1/notices")?;
        let mut found: Vec<Value> = list(&notices["notices"])
            .filter(|one| kinds.iter().any(|kind| one["kind"] == *kind))
            .map(|one| {
                let here = self.talks.iter().find(|(_, t)| one["thread"] == t.id());
                let on = one["body"]["ref"].as_str().map(unversioned);
                let about = self.names.iter().find(|(r, _)| Some(r.as_str()) == on);
                json!([here.map(|t| t.0), one["kind"], about.map(|a| a.1)])
            })
            .collect();
        found.sort_by_cached_key(Value::to_string);
        Ok(json!(found))
    }

    /// ACZが `products` の変化を、ここから `times` まとまり読み、呼び出しが静まるまで待つ。届けるものは、
    /// 読んだまとまりの中で保存される。届いたかで待たないのは、守りを外すと届かないため。
    pub fn read(&self, products: &[&str], times: usize) -> Step<()> {
        const QUIET: Duration = Duration::from_secs(10);
        let count = |product: &&str| -> Step<(usize, usize)> {
            let changes = self.t.relayed(product, "--after")?;
            // 製品からの呼び出しは、どれも `--json` が付く。
            Ok((changes, self.t.relayed(product, "--json")?))
        };
        let mut seen = products.iter().map(count).collect::<Step<Vec<_>>>()?;
        let mut read: Vec<(usize, Option<Instant>)> = vec![(0, None); products.len()];
        let mut moved = Instant::now();
        let end = Instant::now() + self.t.limits().call();
        while read.iter().any(|(n, _)| *n < times) || moved.elapsed() < QUIET {
            if Instant::now() >= end {
                return Err("時間切れ: ACZが変化を読みに来ない".into());
            }
            thread::sleep(Duration::from_millis(500));
            for (i, product) in products.iter().enumerate() {
                let now = count(product)?;
                if now.0 > seen[i].0 {
                    let (n, last) = &mut read[i];
                    if last.is_none_or(|at| at.elapsed() >= QUIET) {
                        *n += 1;
                    }
                    *last = Some(Instant::now());
                }
                if now != seen[i] {
                    moved = Instant::now();
                    seen[i] = now;
                }
            }
        }
        Ok(())
    }
}
