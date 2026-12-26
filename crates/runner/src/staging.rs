//! 索引の返事を調べるシナリオ（IGK-4）の用意。表の1行を1回の変更にし、できた対象に名前を付けて、
//! 送れないものの目印と参照を覚える。WMHとKBPで同じ。

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::actor::list;
use crate::planted::{Limit, Planted};
use crate::scenarios::Stage;
use crate::trial::Step;
use crate::wmh::bare;

/// 用意の1手。語、する人、入力、返事の対象に付ける名前（空白で区切る）。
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
        }
    }

    pub fn set(&mut self, name: &str, text: &str) {
        self.words.insert(name.to_owned(), text.to_owned());
    }

    pub fn lay(&mut self, rows: &[Row]) -> Step<()> {
        static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"MK\w+").expect("目印の式"));
        for &(words, who, input, names) in rows {
            let words = self.fill(words)?;
            let words: Vec<&str> = words.split(' ').collect();
            let label = self.label("用意");
            let t = self.stage.t;
            let ask = match who {
                'P' => self.stage.person.ask(self.product, &label, &words),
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
                    agent.ask(self.product, &label, &words)
                }
            };
            let filled = self.fill(input)?;
            let ask = match filled.as_str() {
                "" => ask,
                text => ask.input(serde_json::from_str(text).map_err(|e| format!("{e}: {text}"))?),
            };
            let reply = self.stage.change(ask)?;
            for mark in MARK.find_iter(input) {
                self.planted
                    .word(mark.as_str(), Limit::new(&["codex"], "none"));
            }
            self.register(&words, names, &reply)?;
        }
        Ok(())
    }

    fn register(&mut self, words: &[&str], names: &str, reply: &Value) -> Step<()> {
        let kind = match (words[0], words.get(1).copied()) {
            ("run", Some("report")) => "report",
            ("capture", _) => "entry",
            (first, _) => first,
        };
        let prefix = format!("{}:{kind}/", self.product);
        let items = list(&reply["data"]["items"]);
        let mut refs = items.filter_map(|item| item["ref"].as_str());
        for name in names.split_whitespace() {
            let found = refs.find(|on| on.starts_with(&prefix));
            let on = bare(found.ok_or_else(|| format!("返事に {name} がない: {reply}"))?);
            self.planted.refer(name, on, declared(name));
            self.words.insert(name.to_owned(), on.to_owned());
            self.names.push(name.to_owned());
        }
        Ok(())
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
        let mine: Vec<String> = self.names.iter().map(|name| format!("${name}$")).collect();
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
            for words in [["show", &on], ["history", &on]] {
                if words[0] == "history" && self.product != "wmh" {
                    continue;
                }
                let label = self.label("本人が読む");
                let ask = self.stage.person.ask(self.product, &label, &words);
                told += &ask.run()?.succeeded()?.text();
            }
        }
        Ok(self.planted.missing(&told))
    }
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
