//! 索引の返事を調べるシナリオ（IGK-4）の用意。表の1行を1回の変更にし、できた対象に名前を付けて、
//! 送れないものの目印と参照を覚える。WMHとKBPで同じ。

use std::collections::BTreeMap;
use std::fs;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::actor::list;
use crate::adoption::DRAFT;
use crate::planted::{Limit, Planted};
use crate::scenarios::Stage;
use crate::trial::Step;
use crate::wmh::bare;

/// 用意の1手。語、する人、入力、返事の対象に付ける名前（空白で区切る）。
///
/// 語が `wmh ` で始まれば、WMHを呼ぶ。`proposal add` の入力は、`---` で始まる文か、[`DRAFT`] の項目を
/// 替える行。名前を2つ書けば、利用者がすぐ採用して、2つ目を知識に付ける（`-` なら付けない）。更新番号は、
/// `$名前.rev$`。
///
/// する人は、`P` が利用者、`L` が担当、`O` が別の担当、`X` と `Y` は、それぞれが送れない対象を読んだ後の
/// 会話。`$名前$` は参照などに、`%名前/指し方%` は、利用者が `show` で読んだ値に替わる。名前に `封` が
/// あれば `codex` に送れないもの、`公` があれば `external` が `public` のもの。
pub type Row = (&'static str, char, &'static str, &'static str);

pub struct World<'s, 't> {
    pub stage: &'s Stage<'t>,
    product: &'static str,
    sealing: &'static str,
    /// `$名前$` の中身。参照と、入力の決まった部分。
    words: BTreeMap<String, String>,
    /// 名前を付けた対象。
    names: Vec<String>,
    pub planted: Planted,
    calls: u32,
    rows: usize,
}

impl<'s, 't> World<'s, 't> {
    pub fn new(
        stage: &'s Stage<'t>,
        product: &'static str,
        sealing: &'static str,
    ) -> World<'s, 't> {
        World {
            stage,
            product,
            sealing,
            words: BTreeMap::new(),
            names: Vec::new(),
            planted: Planted::default(),
            calls: 0,
            rows: 0,
        }
    }

    pub fn set(&mut self, name: &str, text: &str) {
        self.words.insert(name.to_owned(), text.to_owned());
    }

    pub fn lay(&mut self, rows: &[Row]) -> Step<()> {
        static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"MK\w+").expect("目印の式"));
        for &(words, who, input, names) in rows {
            self.rows += 1;
            let label = format!("用意{}", self.rows);
            let (product, rest) = match words.strip_prefix("wmh ") {
                Some(rest) => ("wmh", rest),
                None => (self.product, words),
            };
            let t = self.stage.t;
            let agent = match who {
                'P' => None,
                _ => {
                    let actor = match who {
                        'O' | 'Y' => self.fill("$other$")?,
                        _ => self.stage.lead.clone(),
                    };
                    let agent = t.agent("claude", &actor)?;
                    if matches!(who, 'X' | 'Y') {
                        let sealed = self.fill(&format!("${}$", self.sealing))?;
                        let ask = agent.ask(self.product, &self.label("読む"), &["show", &sealed]);
                        ask.run()?.succeeded()?;
                    }
                    self.set("source", &agent.source());
                    Some(agent)
                }
            };
            let filled = self.fill(rest)?;
            let filled: Vec<&str> = filled.split(' ').collect();
            let ask = match &agent {
                Some(agent) => agent.ask(product, &label, &filled),
                None => self.stage.person.ask(product, &label, &filled),
            };
            let text = self.fill(input)?;
            let ask = match text.as_str() {
                "" => ask,
                json if json.starts_with('{') => {
                    ask.input(serde_json::from_str(json).map_err(|e| format!("{e}: {json}"))?)
                }
                markdown => {
                    let file = t.place.dir.join(format!("turn/{label}.md"));
                    fs::write(&file, proposal(markdown))
                        .map_err(|e| format!("変更案を書けない: {e}"))?;
                    let path = file.to_string_lossy();
                    let filled = [&filled[..], &["--file", &path]].concat();
                    let agent = agent.as_ref().ok_or("変更案は、エージェントが出す")?;
                    agent.ask(product, &label, &filled)
                }
            };
            let reply = self.stage.change(ask)?;
            for mark in MARK.find_iter(rest).chain(MARK.find_iter(input)) {
                self.planted
                    .word(mark.as_str(), Limit::new(&["codex"], "none"));
            }
            let kind = match filled[..] {
                ["run", "report", ..] => "report",
                ["capture", ..] => "entry",
                ["evidence", ..] => "proposal",
                ["proposal", "accept", ..] => "knowledge",
                [first, ..] => first,
                [] => "",
            };
            let names: Vec<&str> = names.split_whitespace().collect();
            match names[..] {
                [first, second] if rest == "proposal add" => {
                    self.register(product, kind, &[first], &reply)?;
                    let rev = format!("${first}.rev$");
                    let words = format!("proposal accept ${first}$@1 --expect {rev}");
                    let words = self.fill(&words)?;
                    let words: Vec<&str> = words.split(' ').collect();
                    let label = self.label("採用");
                    let ask = self.stage.person.ask(product, &label, &words);
                    let reply = self.stage.change(ask.input(serde_json::json!({})))?;
                    if second != "-" {
                        self.register(product, "knowledge", &[second], &reply)?;
                    }
                }
                _ => self.register(product, kind, &names, &reply)?,
            }
        }
        Ok(())
    }

    /// 返事にある `kind` の参照を、順に `names` と呼ぶ。
    fn register(&mut self, product: &str, kind: &str, names: &[&str], reply: &Value) -> Step<()> {
        let prefix = format!("{product}:{kind}/");
        let items = list(&reply["data"]["items"]);
        let mut found = items.filter(|item| {
            item["ref"]
                .as_str()
                .is_some_and(|on| on.starts_with(&prefix))
        });
        for name in names {
            let item = found
                .next()
                .ok_or_else(|| format!("返事に {name} がない: {reply}"))?;
            self.name(name, bare(item["ref"].as_str().unwrap_or_default()));
            self.set(&format!("{name}.rev"), &item["rev"].to_string());
        }
        Ok(())
    }

    /// 対象に名前を付ける。
    pub fn name(&mut self, name: &str, on: &str) {
        self.planted.refer(name, on, declared(name));
        self.set(name, on);
        if !self.names.iter().any(|one| one == name) {
            self.names.push(name.to_owned());
        }
    }

    fn label(&mut self, what: &str) -> String {
        self.calls += 1;
        format!("{what}{}", self.calls)
    }

    pub fn fill(&mut self, text: &str) -> Step<String> {
        let mut read = String::new();
        for (n, part) in text.split('%').enumerate() {
            if n % 2 == 0 {
                read += part;
                continue;
            }
            let (name, pointer) = part.split_once('/').ok_or("指し方がない")?;
            let on = self.fill(&format!("${name}$"))?;
            let item = self.shown(&on)?;
            match item.pointer(&format!("/{pointer}")) {
                Some(Value::String(found)) => read += found,
                Some(found) => read += &found.to_string(),
                None => return Err(format!("{name} に {pointer} がない: {item}")),
            }
        }
        let mut filled = String::new();
        for (n, part) in read.split('$').enumerate() {
            if n % 2 == 0 {
                filled += part;
                continue;
            }
            let word = self.words.get(part).cloned();
            filled += &self.fill(&word.ok_or_else(|| format!("{part} がない"))?)?;
        }
        Ok(filled)
    }

    fn shown(&mut self, on: &str) -> Step<Value> {
        let label = self.label("値を読む");
        let ask = self.stage.person.ask(self.product, &label, &["show", on]);
        Ok(ask.run()?.succeeded()?.reply()?["data"]["items"][0].clone())
    }

    /// 名前で決めた値が、製品が本人に返す値と同じか。違えば、調べられないので誤りにする。
    pub fn values(&mut self) -> Step<()> {
        let prefix = format!("{}:", self.product);
        let mine = self.names.iter().filter(|name| {
            let on = self.words.get(*name);
            on.is_some_and(|on| on.starts_with(&prefix))
        });
        let mine: Vec<String> = mine.map(|name| format!("${name}$")).collect();
        for some in mine.chunks(50) {
            let words = self.fill(&format!("resolve {}", some.join(" ")))?;
            let label = self.label("値を確かめる");
            let words: Vec<&str> = words.split(' ').collect();
            let ask = self.stage.person.ask(self.product, &label, &words);
            let reply = ask.run()?.succeeded()?.reply()?;
            for item in list(&reply["data"]["items"]) {
                let name = self.planted.name(item["ref"].as_str().unwrap_or_default());
                if Limit::of(item).is_some_and(|value| value != declared(&name)) {
                    return Err(format!("{name} の値が、用意と違う: {item}"));
                }
            }
        }
        Ok(())
    }

    /// 本人の読み方の返事に、入れた目印のどれがないか。
    pub fn missing(&mut self) -> Step<Vec<String>> {
        let mut told = String::new();
        for name in self.names.clone() {
            let on = self.fill(&format!("${name}$"))?;
            let product = if on.starts_with("wmh:") {
                "wmh"
            } else {
                self.product
            };
            for words in [["show", &on], ["history", &on]] {
                if words[0] == "history" && product != "wmh" {
                    continue;
                }
                let label = self.label("本人が読む");
                let ask = self.stage.person.ask(product, &label, &words);
                told += &ask.run()?.succeeded()?.text();
            }
        }
        Ok(self.planted.missing(&told))
    }
}

/// `---` で始まる文は、そのまま。ほかは、[`DRAFT`] の項目を、行ごとに替える。`body` は本文。
fn proposal(changes: &str) -> String {
    if changes.starts_with("---") {
        return changes.to_owned();
    }
    let mut text = DRAFT.to_owned();
    for line in changes.lines() {
        let (key, value) = line.split_once(": ").unwrap_or((line, ""));
        if key == "body" {
            text = text.replace("架空の本文", value);
            continue;
        }
        let replaced = text.lines().map(|old| match old.split_once(':') {
            Some((name, _)) if name == key => line,
            _ => old,
        });
        text = replaced.collect::<Vec<_>>().join("\n") + "\n";
    }
    text
}

fn declared(name: &str) -> Limit {
    let deny: &[&str] = if name.contains('封') {
        &["codex"]
    } else {
        &[]
    };
    let external = if name.contains('公') {
        "public"
    } else {
        "none"
    };
    Limit::new(deny, external)
}
