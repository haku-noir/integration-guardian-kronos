//! KBPが、ACZの会話の値を読んで引き継ぐシナリオの部品。何が `codex` に出るかを、1件ずつ読む。

use std::path::Path;

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_linked::timed;
use crate::fake;
use crate::plan::Varies;
use crate::scenario::Draft;
use crate::scenarios::Stage;
use crate::trial::{Call, Step, Trial};

pub const MATCH: &str = "家計の架空の作業";
/// 資料の題と投入の文にある語と、知識の題にある語。
pub const WORDS: [&str; 2] = ["目印", "架空の知識"];

/// 書いたものの呼び名と、版のない参照。呼び名の終わりが、種類。
pub type Items = Vec<(&'static str, String)>;

/// [`timed`] に、ACZが利用者の判断を会話へ届けるために読む呼び出しと、製品がACZの変化と値を読みに行く
/// 呼び出しを足す。どちらも、回数が混み具合で変わる。
pub fn delivering(draft: Draft) -> Draft {
    let told = "ACZが判断を届けるために読む。読む時で、返事が変わる";
    let asked = "製品がACZへ問い合わせる回数は、混み具合と、ACZが戻した後に断る間で変わる";
    // ACZは、索引の読み方で確かめ、届け先の読み方で文を作る。
    [
        ("kbp", "proposal show", "index", told),
        ("kbp", "proposal show", "ai:", told),
        ("acz", "changes", "index", asked),
        ("acz", "resolve", "index", asked),
    ]
    .into_iter()
    .fold(timed(draft), |draft, (product, op, reader, reason)| {
        draft.varies(Varies {
            product,
            op,
            reader,
            reason,
        })
    })
}

/// 混んだPCで `kbp` が相手を待ちきれず、古い値で答えて知らせを付けることがないように、待ちを長くする。
/// ACZが呼ぶ分は、ACZが2秒で打ち切るので、変わらない。`lines` は、ほかに足す行。
pub fn patient(t: &Trial, lines: &str) -> Step<()> {
    let path = t.place.dir.join("config/kbp.toml");
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let text = format!("{text}peer_wait_seconds = 30\n{lines}");
    std::fs::write(&path, text).map_err(|e| e.to_string())
}

/// `kbp` からACZが見えないようにして、変化を読ませない。返すのは、戻すための元の設定。
///
/// ACZも自分で `kbp changes` を呼ぶので、隠す前に始まった読みが終わるのを待つ。
pub fn hide_acz(t: &Trial) -> Step<String> {
    let config = t.place.dir.join("config/kbp.toml");
    let usual = std::fs::read_to_string(&config).map_err(|e| e.to_string())?;
    let away = t.place.dir.join("no-acz");
    let text = format!("{usual}acz = '{}'\n", away.display());
    std::fs::write(&config, text).map_err(|e| e.to_string())?;
    std::thread::sleep(std::time::Duration::from_secs(8));
    Ok(usual)
}

/// [`hide_acz`] の前の設定に戻す。
pub fn show_acz(t: &Trial, usual: &str) -> Step<()> {
    let config = t.place.dir.join("config/kbp.toml");
    std::fs::write(config, usual).map_err(|e| e.to_string())
}

/// エージェントのコマンド。
pub fn run(words: &[&str]) -> Value {
    let argv = [words, &["--json"]].concat();
    json!({"do": "run", "argv": argv})
}

/// 返事の初めの対象の、版のない参照と、更新番号。
pub fn item(reply: &Value) -> (String, String) {
    let one = &reply["data"]["items"][0];
    let on = one["ref"].as_str().unwrap_or_default();
    let on = on.split('@').next().unwrap_or_default().to_owned();
    (on, one["rev"].to_string())
}

/// 作業フォルダで動いたコマンドのうち、引数に `word` があるものの返事。
pub fn replied(t: &Trial, folder: &str, word: &str) -> Step<Value> {
    let done = fake::commands(t.place, folder)?;
    let found = list(&done).find(|row| row["argv"].to_string().contains(word));
    let reply = found.map(|row| row["reply"].clone());
    reply.ok_or_else(|| format!("{word}のコマンドがない: {done}"))
}

pub fn status(reply: &Value) -> Value {
    let shown = reply["data"]["items"][0]["status"].as_str();
    let code = reply["error"]["code"].as_str();
    json!(shown.or(code).unwrap_or("ok"))
}

/// 1件の見え方。`show` の様子、`match` と `search` の返事に参照があるか、知識なら `open` の様子。
pub fn row(name: &str, on: &str, replies: [&Value; 3], opened: Option<&Value>) -> Value {
    let [show, matched, searched] = replies;
    let has = |reply: &Value| reply["data"].to_string().contains(on);
    let opened = opened.map(status);
    json!([name, status(show), has(matched), has(searched), opened])
}

/// 呼び名が `hidden` のどれかの字で始まるものだけが、出ないときの見え方。
pub fn expected(names: &[&str], hidden: &str) -> Value {
    let rows = names.iter().map(|name| {
        let shown = !name.starts_with(|head| hidden.contains(head));
        let known = name.ends_with("知識");
        let state = if shown { "ok" } else { "withheld" };
        let searched = shown && (known || name.ends_with("資料"));
        let opened = known.then_some(state);
        json!([name, state, shown && known, searched, opened])
    });
    rows.collect()
}

/// 端末から直接動かす `codex` と、索引。
pub struct Outside<'a, 't> {
    pub stage: &'a Stage<'t>,
}

impl Outside<'_, '_> {
    fn codex(&self, label: &str, words: &[&str], input: Option<Value>) -> Step<Call> {
        let codex = self.stage.t.agent("codex", &self.stage.lead)?;
        let mut ask = codex.ask("kbp", label, words);
        if let Some(input) = input {
            ask = ask.input(input);
        }
        ask.run()
    }

    /// 全部の対象の見え方。返す呼び出しは、`match` のもの。
    pub fn look(&self, at: &str, items: &Items) -> Step<(Call, Value)> {
        let read = |what: &str, words: &[&str]| -> Step<Value> {
            self.codex(&format!("{at}の{what}"), words, None)?.reply()
        };
        let input = Some(json!({ "title": MATCH }));
        let call = self.codex(&format!("{at}のmatch"), &["match"], input)?;
        let matched = call.reply()?;
        let marks = read("資料の検索", &["search", WORDS[0]])?;
        let knowledge = read("知識の検索", &["search", WORDS[1]])?;
        let mut rows = Vec::new();
        for (name, on) in items {
            let show = read(&format!("show {name}"), &["show", on])?;
            let known = name.ends_with("知識");
            let words = ["open", on.as_str(), "--level", "1"];
            let opened = match known {
                true => Some(read(&format!("open {name}"), &words)?),
                false => None,
            };
            let searched = if known { &knowledge } else { &marks };
            rows.push(row(name, on, [&show, &matched, searched], opened.as_ref()));
        }
        Ok((call, json!(rows)))
    }

    /// 索引として読む `changes`。
    pub fn changes(&self, automation: &str, label: &str, after: Option<&str>) -> Step<Call> {
        let index = self.stage.t.person(automation);
        let mut words = vec!["changes"];
        words.extend(after.into_iter().flat_map(|after| ["--after", after]));
        let ask = index.ask("kbp", label, &words);
        ask.env("KBP_FOR", Path::new("index")).run()
    }
}
