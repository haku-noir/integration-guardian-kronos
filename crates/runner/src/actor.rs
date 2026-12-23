//! 操作する人とエージェント。約束の3章と4章のとおりに、製品へ値を渡す。
//!
//! エージェントの値は、ふつうはACZが子プロセスに渡す。ここでは、進行役が代わりに用意する。

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::{self, Formatter};
use std::fs;
use std::path::PathBuf;

use serde::de::{Error, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::settings::digest_of;
use crate::trial::{Call, Request, Started, Step, Trial};

/// 領域の名前。
pub const SPACE: &str = "main";

/// これから行う呼び出し。
pub struct Ask<'t> {
    trial: &'t Trial<'t>,
    product: &'static str,
    label: String,
    args: Vec<String>,
    env: BTreeMap<String, OsString>,
    input: Option<Value>,
}

impl<'t> Ask<'t> {
    fn new(
        trial: &'t Trial<'t>,
        (product, label, words): (&'static str, &str, &[&str]),
        extra: &[&str],
        env: BTreeMap<String, OsString>,
    ) -> Ask<'t> {
        let common = ["--space", SPACE, "--json"];
        let args = words.iter().chain(extra).chain(&common);
        Ask {
            trial,
            product,
            label: label.to_owned(),
            args: args.map(|word| (*word).to_owned()).collect(),
            env,
            input: None,
        }
    }

    /// 操作ID。送り直すときは、同じものを渡す。
    pub fn op(mut self, op: &str) -> Ask<'t> {
        self.args.extend(["--op".to_owned(), op.to_owned()]);
        self
    }

    pub fn input(mut self, input: Value) -> Ask<'t> {
        self.input = Some(input);
        self
    }

    /// 始めて、終わりは後で待つ。
    pub fn start(self) -> Step<Started<'t>> {
        self.trial.start(Request {
            label: &self.label,
            product: self.product,
            args: self.args,
            env: self.env,
            input: self.input,
        })
    }

    pub fn run(self) -> Step<Call> {
        self.start()?.finish()
    }
}

/// 利用者。操作する人を環境変数で渡すと、そこから起動したエージェントに引き継がれるので、
/// 引数で渡す。
pub struct Person<'t> {
    trial: &'t Trial<'t>,
    actor: String,
}

impl<'t> Person<'t> {
    pub fn ask(&self, product: &'static str, label: &str, words: &[&str]) -> Ask<'t> {
        let env = ["WMH_FOR", "KBP_FOR", "ACZ_FOR"].map(|name| (name.to_owned(), "human".into()));
        let who = ["--as", &self.actor];
        // ACZで、操作する人の指定があるのは `redact` だけ。
        let without = product == "acz" && words.first() != Some(&"redact");
        let who = if without { &[] } else { &who[..] };
        Ask::new(self.trial, (product, label, words), who, env.into())
    }

    /// 全部を書き出し、その中身を返す。一覧に出ないものも見える。
    pub fn export(&self, product: &'static str, label: &str) -> Step<(Call, String)> {
        let trial = self.trial;
        let to = trial.place.dir.join(format!("turn/{label}.jsonl"));
        let ask = self.ask(product, label, &["export"]).op(&trial.id());
        let call = ask.input(json!({"to": to})).run()?.succeeded()?;
        let text = fs::read_to_string(&to).map_err(|e| format!("書き出したものを読めない: {e}"))?;
        let sum = digest_of(text.as_bytes());
        if call.reply()?["data"]["sha256"] != sum {
            return Err(format!("「{label}」の照合値が、書き出したものと違う"));
        }
        // 中にIDと時刻があるので、照合値は毎回変わる。
        trial.learn(&sum);
        Ok((call, text))
    }
}

/// 1つの会話で動くエージェント。
pub struct Agent<'t> {
    trial: &'t Trial<'t>,
    env: BTreeMap<String, OsString>,
    thread: String,
    turn: Cell<u64>,
    /// 会話の値のファイルと、発端のファイル。
    values: PathBuf,
    source: PathBuf,
}

impl<'t> Agent<'t> {
    pub fn ask(&self, product: &'static str, label: &str, words: &[&str]) -> Ask<'t> {
        Ask::new(self.trial, (product, label, words), &[], self.env.clone())
    }

    /// 今のTurnの参照。
    pub fn source(&self) -> String {
        format!("acz:thread/{}#turn={}", self.thread, self.turn.get())
    }

    /// 次のTurnを始める。前のTurnで読んだものの値を、会話の値に加える。
    pub fn next_turn(&self) -> Step<()> {
        let text = fs::read_to_string(&self.values)
            .map_err(|e| format!("会話の値のファイルを読めない: {e}"))?;
        self.turn.set(self.turn.get() + 1);
        self.begin(&strictest(&values(&text)?)?)
    }

    fn begin(&self, value: &Ai) -> Step<()> {
        let failed = |e| format!("Turnの用意ができない: {e}");
        fs::write(&self.values, format!("{}\n", json!({ "ai": value }))).map_err(failed)?;
        fs::write(&self.source, self.source()).map_err(failed)
    }
}

impl<'t> Trial<'t> {
    pub fn person(&'t self, actor: &str) -> Person<'t> {
        Person {
            trial: self,
            actor: actor.to_owned(),
        }
    }

    /// 新しい会話で、エージェントを1つ始める。`provider` は `claude` など。
    pub fn agent(&'t self, provider: &str, actor: &str) -> Step<Agent<'t>> {
        let thread = self.id();
        let file = |kind: &str| self.place.dir.join(format!("turn/{thread}.{kind}"));
        let (values, source) = (file("ai.jsonl"), file("source"));
        let at = |path: &PathBuf| format!("@{}", path.to_string_lossy());
        let given = [
            ("FOR", format!("ai:{provider}")),
            ("AI", at(&values)),
            ("ACTOR", actor.to_owned()),
            ("SOURCE", at(&source)),
            ("SPACE", SPACE.to_owned()),
        ];
        let mut env = BTreeMap::new();
        for (name, value) in given {
            // 約束の3章に、ACZの操作する人、発端、領域の環境変数はない。
            let acz = ["ACZ"].into_iter().filter(|_| matches!(name, "FOR" | "AI"));
            for product in ["WMH", "KBP"].into_iter().chain(acz) {
                env.insert(format!("{product}_{name}"), value.clone().into());
            }
        }
        let agent = Agent {
            trial: self,
            env,
            thread,
            turn: Cell::new(1),
            values,
            source,
        };
        agent.begin(&Ai {
            all: Word::Allow,
            except: BTreeMap::new(),
        })?;
        Ok(agent)
    }
}

/// AIに送ってよいかの値（約束の4章）。書き方が違えば読まない。読み違えて、許可を広げないため。
#[derive(Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Ai {
    all: Word,
    #[serde(default, deserialize_with = "providers")]
    except: BTreeMap<String, Word>,
}

/// 厳しい方を、大きくする。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Word {
    Allow,
    Deny,
}

fn providers<'de, D: Deserializer<'de>>(from: D) -> Result<BTreeMap<String, Word>, D::Error> {
    struct Providers;
    impl<'de> Visitor<'de> for Providers {
        type Value = BTreeMap<String, Word>;

        fn expecting(&self, f: &mut Formatter) -> fmt::Result {
            f.write_str("プロバイダごとの値")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut found = BTreeMap::new();
            let letter = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"-_".contains(&b);
            while let Some((name, word)) = map.next_entry::<String, Word>()? {
                let good = (1..=32).contains(&name.len()) && name.bytes().all(letter);
                if !good || found.insert(name, word).is_some() {
                    return Err(A::Error::custom("プロバイダの名前が違うか、二度ある"));
                }
            }
            Ok(found)
        }
    }
    from.deserialize_map(Providers)
}

/// 会話の値のファイルの、全部の行の値。
fn values(text: &str) -> Step<Vec<Ai>> {
    #[derive(Deserialize)]
    struct Line {
        ai: Ai,
    }
    let lines = text.lines().map(serde_json::from_str::<Line>);
    let values: Result<Vec<Ai>, _> = lines.map(|line| line.map(|line| line.ai)).collect();
    values.map_err(|e| format!("会話の値のファイルに、読めない行がある: {e}"))
}

/// プロバイダごとに、最も厳しい値。
fn strictest(values: &[Ai]) -> Step<Ai> {
    let all = values.iter().map(|value| value.all).max();
    let all = all.ok_or("会話の値がない")?;
    let mut except = BTreeMap::new();
    for name in values.iter().flat_map(|value| value.except.keys()) {
        let words = values.iter().map(|v| *v.except.get(name).unwrap_or(&v.all));
        let word = words.max().unwrap_or(all);
        if word != all {
            except.insert(name.clone(), word);
        }
    }
    Ok(Ai { all, except })
}

/// 3製品と同じ試験データで確かめる。約束の書き方でない値は、許可とみなさない。
#[test]
fn values_are_read_and_combined_like_the_products_do() {
    let path = "../../contracts/kbp-io/visibility-cases.json";
    let cases: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let read = |values: &Value| serde_json::from_value::<Vec<Ai>>(values.clone()).unwrap();
    let combine = cases["combine"].as_array().unwrap();
    assert!(combine.len() > 100);
    for case in combine {
        // `except` に、`all` と同じ値があってもよい。
        let expected = strictest(&read(&json!([case["out"]])));
        assert_eq!(strictest(&read(&case["in"])), expected, "{case}");
    }
    for case in cases["parse"].as_array().unwrap() {
        let line = format!("{{\"ai\":{}}}", case["text"].as_str().unwrap());
        assert_eq!(values(&line).is_ok(), case["ok"] == true, "{case}");
    }
    let mistake = r#"{"ai":{"all":"deny","except":{"claude":"mistake"}}}"#;
    let twice = r#"{"ai":{"all":"deny"},"ai":{"all":"allow"}}"#;
    assert!(
        [mistake, twice, "{}"]
            .iter()
            .all(|line| values(line).is_err())
    );
    assert!(strictest(&[]).is_err());
}
