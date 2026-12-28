//! 操作する人とエージェント。約束の3章と4章のとおりに、製品へ値を渡す。
//!
//! エージェントの値は、ふつうはACZが子プロセスに渡す。ここでは、進行役が代わりに用意する。

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::{self, Formatter};
use std::fs;
use std::path::{Path, PathBuf};

use serde::de::{Error, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use crate::settings::digest_of;
use crate::trial::{Call, Request, Started, Step, Trial};
use crate::ulid;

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
    stdin: Option<String>,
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
            stdin: None,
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

    /// 標準入力に渡す、短い文字列。
    pub fn stdin(mut self, text: &str) -> Ask<'t> {
        self.stdin = Some(text.to_owned());
        self
    }

    /// 環境変数を1つ替える。場所の外は指せない。
    pub fn env(mut self, name: &str, value: &Path) -> Ask<'t> {
        self.env.insert(name.to_owned(), value.into());
        self
    }

    /// 環境変数を1つ、渡さない。
    pub fn unset(mut self, name: &str) -> Ask<'t> {
        self.env.remove(name);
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
            stdin: self.stdin,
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
        // ACZで、操作する人の指定があるのは `redact` だけ。`init` の前は、まだ名前がない。
        let other = product == "acz" && words.first() != Some(&"redact");
        let without = other || self.actor.is_empty();
        let who = if without { &[] } else { &who[..] };
        Ask::new(self.trial, (product, label, words), who, env.into())
    }

    /// 場所にある、KBPの投入の全部。`source` は、送った時の発端。
    ///
    /// 書き出しの形は約束にないので、そこからはIDだけを集め、中身は公開操作で読む。約束の `show`
    /// には発端がないので、`links` で読む。
    pub fn entries(&self, label: &str, source: &str) -> Step<Entries> {
        let exported = self.export("kbp", &format!("{label}（書き出し）"))?;
        let exported = refs(&exported, "kbp:entry/");
        let ask = |what: &str, words: &[&str]| {
            let label = format!("{label}（{what}）");
            self.ask("kbp", &label, words).run()?.succeeded()
        };
        let links = ask("一覧", &["links", source])?;
        let listed = links.refs("kbp:entry/")?;
        let rows = links.reply()?["data"]["results"][0]["items"].clone();
        let source_of = |entry: &str| {
            let mut mine = list(&rows).filter(|row| row["role"] == "source");
            mine.find(|row| row["ref"] == entry)
                .map_or(Value::Null, |row| row["to"].clone())
        };
        let extra = listed.iter().filter(|entry| !exported.contains(entry));
        let asked: Vec<&String> = exported.iter().chain(extra).collect();
        let read = |op| self.opened("kbp", label, op, &asked);
        let (mut saved, mut split) = (BTreeMap::new(), BTreeSet::new());
        let mut sources_differ = BTreeSet::new();
        let answers = read("resolve")?.into_iter().zip(read("show")?);
        for (entry, (resolved, shown)) in asked.iter().zip(answers) {
            let exists = |item: &Value| match item["status"].as_str() {
                Some("ok") if exported.contains(entry) => Ok(true),
                Some("ok") => Err(format!("書き出しに、一覧の投入がない: {entry}")),
                Some("not_found") => Ok(false),
                _ => Err(format!("投入か確かめられない: {item}")),
            };
            let opened = exists(&shown)?;
            if exists(&resolved)? != opened {
                split.insert((*entry).clone());
            }
            if opened {
                let body = shown["detail"]["body"].as_str();
                let body = body.ok_or_else(|| format!("投入の本文を読めない: {shown}"))?;
                let source = source_of(entry);
                let shown = shown["detail"].get("source");
                if shown.is_some_and(|shown| *shown != source) {
                    sources_differ.insert((*entry).clone());
                }
                saved.insert((*entry).clone(), (body.to_owned(), source));
            }
        }
        Ok(Entries {
            links,
            listed,
            saved,
            split,
            sources_differ,
        })
    }

    /// `op`（`resolve` か `show`）の返事の、聞いた参照ごとの項目。50件ずつ聞く。
    pub(crate) fn opened(
        &self,
        product: &'static str,
        label: &str,
        op: &str,
        asked: &[&String],
    ) -> Step<Vec<Value>> {
        let mut items = Vec::new();
        for (index, part) in asked.chunks(50).enumerate() {
            let refs = part.iter().map(|entry| entry.as_str());
            let words: Vec<&str> = [op].into_iter().chain(refs).collect();
            let label = format!("{label}（{op}{}）", index + 1);
            let call = self.ask(product, &label, &words).run()?.succeeded()?;
            items.extend(in_order(&call.whole()?["data"]["items"], part)?);
        }
        Ok(items)
    }

    /// 全部を書き出し、その中のIDを、重なりを除いて返す。何のIDかは、分からない。
    pub(crate) fn export(&self, product: &'static str, label: &str) -> Step<Vec<String>> {
        let mut found: Vec<String> = Vec::new();
        for id in ulid::all(&self.written(product, label)?) {
            if !found.iter().any(|known| known == id) {
                found.push(id.to_owned());
            }
        }
        Ok(found)
    }

    /// 全部を書き出し、読み解いてから書き直した文。文字列とキーは、元の書き方によらず、そのまま出る。
    pub(crate) fn written(&self, product: &'static str, label: &str) -> Step<String> {
        let trial = self.trial;
        // 入力のファイル（`<名前>.json`）と重ならない名前にする。製品は、上書きを断る。
        let to = trial.place.dir.join(format!("turn/{label}.out"));
        let ask = self.ask(product, label, &["export"]).op(&trial.id());
        let call = ask.input(json!({"to": to})).run()?.succeeded()?;
        let text = trial.place.read_file(&to)?;
        let sum = digest_of(&text);
        if call.reply()?["data"]["sha256"] != sum {
            return Err(format!("「{label}」の照合値が、書き出したものと違う"));
        }
        // 中にIDと時刻があるので、照合値は毎回変わる。
        trial.learn(&sum);
        // 全体で1つのJSONでも、1行に1つでもよい。
        let values = serde_json::Deserializer::from_slice(&text).into_iter::<Value>();
        let values: Result<Vec<Value>, _> = values.collect();
        let values = values.map_err(|e| format!("書き出したものを読み解けない: {e}"))?;
        Ok(json!(values).to_string())
    }
}

/// `prefix`（`kbp:entry/` など）の参照の形にしたID。
pub(crate) fn refs(ids: &[String], prefix: &str) -> Vec<String> {
    ids.iter().map(|id| format!("{prefix}{id}")).collect()
}

/// 保存された投入と、発端から引いた一覧。
pub struct Entries {
    pub links: Call,
    /// 一覧に出た投入の参照。
    pub listed: BTreeSet<String>,
    /// `show` で開けた投入の、本文と発端。発端がなければ `null`。
    pub saved: BTreeMap<String, (String, Value)>,
    /// `resolve` と `show` で、あるかないかの答えが違う参照。
    pub split: BTreeSet<String>,
    /// `show` に発端があり、`links` のものと違う参照。
    pub sources_differ: BTreeSet<String>,
}

/// 聞いた参照の順に並べた項目。返事の順番は、約束で決まっていない。
pub(crate) fn in_order(items: &Value, asked: &[&String]) -> Step<Vec<Value>> {
    let told: BTreeMap<&str, &Value> = list(items)
        .filter_map(|item| Some((item["ref"].as_str()?, item)))
        .collect();
    let found: Option<Vec<Value>> = asked
        .iter()
        .map(|entry| told.get(entry.as_str()).map(|item| (*item).clone()))
        .collect();
    // 余りと重なりは、数で分かる。
    let same = list(items).count() == asked.len();
    found
        .filter(|_| same)
        .ok_or_else(|| format!("聞いた参照のとおりに答えない: {items}"))
}

#[test]
fn items_are_matched_by_reference() {
    let (a, b) = ("a".to_owned(), "b".to_owned());
    let asked = [&a, &b];
    let (one, two) = (json!({"ref": "a"}), json!({"ref": "b", "n": 1}));
    let expected = vec![one.clone(), two.clone()];
    assert_eq!(in_order(&json!([two, one]), &asked), Ok(expected));
    // 欠け、余り、重なり、別の参照。
    for wrong in [
        json!([one]),
        json!([one, two, {"ref": "c"}]),
        json!([one, two, two]),
        json!([one, one]),
        json!([one, {"ref": "c"}]),
        json!([one, two, {}]),
    ] {
        assert!(in_order(&wrong, &asked).is_err(), "{wrong}");
    }
}

/// 毎回変わる参照を、名前に替えた集まり。名前のないものは、参照のまま残す。
pub fn named<'r>(refs: impl IntoIterator<Item = &'r String>, names: &[(&str, &Value)]) -> Value {
    let name = |entry: &String| {
        let known = names.iter().find(|(_, known)| *known == entry);
        known.map_or(entry.clone(), |(name, _)| (*name).to_owned())
    };
    let names: BTreeSet<String> = refs.into_iter().map(name).collect();
    json!(names)
}

pub(crate) fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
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

    /// 会話の値のファイルの、今の全部の行。
    pub(crate) fn read(&self) -> Step<Vec<Value>> {
        let text = fs::read_to_string(&self.values);
        let text = text.map_err(|e| format!("会話の値のファイルを読めない: {e}"))?;
        let lines: Result<_, _> = text.lines().map(serde_json::from_str).collect();
        lines.map_err(|e| format!("会話の値のファイルに、読めない行がある: {e}"))
    }

    fn begin(&self, value: &Ai) -> Step<()> {
        let failed = |e| format!("Turnの用意ができない: {e}");
        fs::write(&self.values, format!("{}\n", json!({ "ai": value }))).map_err(failed)?;
        fs::write(&self.source, self.source()).map_err(failed)
    }
}

impl<'t> Trial<'t> {
    /// 利用者。`init` の前で、まだ名前がなければ、`actor` は空にする。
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
    let read = |line| {
        // 型を先に見る。そのまま読むと、`["allow"]` や `{"allow":null}` も受け取ってしまう。
        let ai = &serde_json::from_str::<Value>(line)?["ai"];
        let except = ai["except"].as_object();
        let words = except.is_none_or(|map| map.values().all(Value::is_string));
        if !ai["all"].is_string() || !words {
            return Err(serde_json::Error::custom("値の型が違う"));
        }
        serde_json::from_str::<Line>(line).map(|line| line.ai)
    };
    let values: Result<Vec<Ai>, _> = text.lines().map(read).collect();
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
    let typed = r#"{"ai":{"all":"deny","except":{"claude":{"allow":null}}}}"#;
    let array = r#"{"ai":["allow"]}"#;
    let wrong = [mistake, twice, typed, array, "{}"];
    assert!(wrong.iter().all(|line| values(line).is_err()));
    assert!(strictest(&[]).is_err());
}
