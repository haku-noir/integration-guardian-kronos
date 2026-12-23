//! 操作する人とエージェント。約束の3章と4章のとおりに、製品へ値を渡す。
//!
//! エージェントの値は、ふつうはACZが子プロセスに渡す。ここでは、進行役が代わりに用意する。

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;

use serde_json::{Map, Value, json};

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
        let values: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).map(|row| row["ai"].clone()))
            .collect::<Result<_, _>>()
            .map_err(|e| format!("会話の値のファイルに、読めない行がある: {e}"))?;
        self.turn.set(self.turn.get() + 1);
        self.begin(&strictest(&values)?)
    }

    fn begin(&self, value: &Value) -> Step<()> {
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
        agent.begin(&json!({"all": "allow", "except": {}}))?;
        Ok(agent)
    }
}

/// プロバイダごとに、最も厳しい値（約束の4章）。
fn strictest(values: &[Value]) -> Step<Value> {
    let denies = |value: &Value, provider: &str| match &value["except"][provider] {
        Value::Null => value["all"] == "deny",
        own => own == "deny",
    };
    let known = |value: &&Value| value["all"] == "allow" || value["all"] == "deny";
    if values.is_empty() || !values.iter().all(|value| known(&value)) {
        return Err("会話の値の形が違う".into());
    }
    let word = |deny: bool| Value::from(if deny { "deny" } else { "allow" });
    let all = values.iter().any(|value| value["all"] == "deny");
    let named = values
        .iter()
        .filter_map(|value| value["except"].as_object());
    let names: BTreeSet<&String> = named.flat_map(Map::keys).collect();
    let except: Map<String, Value> = names
        .into_iter()
        .map(|name| (name, values.iter().any(|value| denies(value, name))))
        .filter(|(_, deny)| *deny != all)
        .map(|(name, deny)| (name.clone(), word(deny)))
        .collect();
    Ok(json!({"all": word(all), "except": except}))
}

/// 3製品と同じ試験データで確かめる。
#[test]
fn values_are_combined_like_the_products_do() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../contracts/kbp-io/visibility-cases.json"
    );
    let cases: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let cases = cases["combine"].as_array().unwrap();
    assert!(cases.len() > 100);
    for case in cases {
        let combined = strictest(case["in"].as_array().unwrap()).unwrap();
        // `except` に、`all` と同じ値があってもよい。
        let expected = strictest(std::slice::from_ref(&case["out"])).unwrap();
        assert_eq!(combined, expected, "{case}");
    }
    assert!(strictest(&[]).is_err() && strictest(&[json!({})]).is_err());
}
