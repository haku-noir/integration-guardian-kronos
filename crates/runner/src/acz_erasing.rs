//! ACZの画面から3製品をまとめて消すシナリオの部品。語を3製品に書いて控えを取り、消して、続きを送り、
//! 残る所を見る。
//!
//! 口は、ACZの `crates/server/README.md` の「消去」。

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_linked::{knowledge, link};
use crate::acz_origin::unhurried;
use crate::desk::{Desk, Talk, fine};
use crate::kbp_reading::patient;
use crate::letters::turn;
use crate::scenarios::Stage;
use crate::trial::{Call, Step, Trial};

pub const PATH: &str = "/api/v1/erasures";

/// 3製品をつなぎ、`words` を3製品に書いて、控えを取る。返すのは、画面、会話、控えを取った呼び出し。
pub fn planted<'t>(
    t: &'t Trial<'t>,
    words: &[(&'static str, &str)],
) -> Step<(Desk<'t>, Talk, Call)> {
    let (desk, talk, made, _, ()) = planted_with(t, words, |_, _| Ok(()))?;
    Ok((desk, talk, made))
}

/// [`planted`] と同じ。控えを取る前に `before` を行い、用意の道具と、`before` の返すものも返す。
pub fn planted_with<'t, T>(
    t: &'t Trial<'t>,
    words: &[(&'static str, &str)],
    before: impl FnOnce(&Stage<'t>, &Desk<'t>) -> Step<T>,
) -> Step<(Desk<'t>, Talk, Call, Stage<'t>, T)> {
    let stage = Stage::new(t, true)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    // 渡す知識に語が入るので、KBPの返事が準備の待ちを過ぎると、渡った分が次のTurnに付き、見える場所が
    // 毎回変わる。
    unhurried(t, &desk)?;
    // その日の初めの控えは、最初のTurnで取る。混んだPCでKBPがWMHを待ちきれないと、KBPの分が欠けて、
    // 時が替わるまで取り直さない。
    patient(t, "")?;
    let script: Vec<Value> = std::iter::repeat_n(turn(&[]), 20).flatten().collect();
    let talk = desk.talk("会話", "claude", &script)?;
    let say = |label: &str, text: &str| -> Step<()> {
        fine(&desk.send(label, &talk, &t.id(), text)?)?;
        desk.ended(&format!("{label}の応答の終わり"), &talk)?;
        Ok(())
    };
    // 初めの控えは、その日の最初のTurnの前に裏で取る。語を書く前に済ませて、控えの数をそろえる。
    say("前置き", "架空の前置き")?;
    desk.settled("初めの控えを待つ", "/api/v1/backups", |now| {
        let mut done = list(&now["products"]).filter(|one| one["last"].is_string());
        now["last"].is_string() && done.nth(1).is_some()
    })?;
    for (tag, word) in words {
        let purpose = format!("架空の目的。合言葉は {word}");
        stage.task_for(&format!("作業{tag}を作る"), &purpose)?;
        let title = format!("架空の知識 {word}");
        knowledge(&stage, tag, &title, "架空", "normal")?;
        say(
            &format!("入力{tag}"),
            &format!("架空の入力{tag}。合言葉は {word}"),
        )?;
    }
    let given = before(&stage, &desk)?;
    let words = ["backup", "create", "--as", &stage.admin];
    let ask = t.person("").ask("acz", "控えを取る", &words);
    let made = ask.op(&t.id()).run()?.succeeded()?;
    Ok((desk, talk, made, stage, given))
}

/// `word` が残る所を、製品と、本体か控えかで示す。偽のプロバイダ自身の記録は、消去の届かない所なので除く。
pub fn kept(t: &Trial, word: &str) -> Step<Value> {
    let found = t.holding(word)?;
    let place = |name: &str| match name.split('/').collect::<Vec<_>>()[..] {
        ["data", "cosmos", _, folder, file, ..] => {
            let product = match folder {
                "underworld" => "wmh",
                "ocean" => "kbp",
                "sky" => "acz",
                other => other,
            };
            let backup = file.starts_with("backup");
            format!("{product}の{}", if backup { "控え" } else { "本体" })
        }
        _ => name.to_owned(),
    };
    let names = list(&found).filter_map(Value::as_str);
    let places = names.filter(|name| !name.contains("/fake-cli."));
    Ok(json!(places.map(place).collect::<BTreeSet<_>>()))
}

/// 3製品の本体と控えの全部。[`kept`] の並び。
pub fn everywhere() -> Value {
    json!([
        "aczの控え",
        "aczの本体",
        "kbpの控え",
        "kbpの本体",
        "wmhの控え",
        "wmhの本体"
    ])
}

/// 画面の消去の口。
pub struct Erasing<'a, 't> {
    pub t: &'a Trial<'t>,
    pub desk: &'a Desk<'t>,
}

impl Erasing<'_, '_> {
    /// 見る。次に渡す番号は、起動のたびに変わる鍵の照合値なので、覚えさせる。
    fn look(&self, label: &str, word: &str, of: Option<&str>) -> Step<Value> {
        let mut body = json!({ "word": word });
        if let Some(of) = of {
            body["of"] = json!(of);
        }
        let path = format!("{PATH}/look");
        let reply = fine(&self.desk.call(label, "POST", &path, Some(body))?)?;
        self.t.learn(reply["seen"].as_str().unwrap_or_default());
        Ok(reply)
    }

    /// 見て、消し始める。返すのは、操作ID、見た返事、送った中身。
    pub fn erase(&self, tag: &str, word: &str) -> Step<(String, Value, Value)> {
        let seen = self.look(&format!("{tag}を見る"), word, None)?;
        let op = self.t.id();
        let reason = format!("架空の訳{tag}");
        let body =
            json!({"word": word, "seen": seen["seen"], "reason": reason, "accept": seen["needs"]});
        let label = format!("{tag}を消す");
        let sent = self.desk.change(&label, PATH, &op, body.clone())?;
        // 守りを外すと呼ばないので、返事がない。
        if sent.exit().is_some() {
            fine(&sent)?;
        }
        Ok((op, seen, body))
    }

    /// 動いている消去がなくなるまで待つ。返すのは、いちばん新しい消去。
    pub fn ended(&self, label: &str) -> Step<(Call, Value)> {
        let idle = |now: &Value| now["erasures"][0]["now"].is_null();
        let call = self.desk.until(label, PATH, idle)?;
        let newest = call.reply()?["erasures"][0].clone();
        Ok((call, newest))
    }

    /// 文字列を入れ直して見て、続きを送り、終わりを待つ。
    pub fn resume(&self, name: &str, word: &str, op: &str) -> Step<(Call, Value)> {
        let seen = self.look(&format!("{name}の見直し"), word, Some(op))?;
        let body = json!({"word": word, "seen": seen["seen"], "accept": seen["needs"]});
        let path = format!("{PATH}/{op}/resume");
        self.desk
            .call(&format!("{name}の続き"), "POST", &path, Some(body))?;
        self.ended(&format!("{name}の続きの後"))
    }
}

/// 製品ごとの様子。並びは、WMH、KBP、ACZ。
pub fn states(erasure: &Value) -> Value {
    json!(
        list(&erasure["products"])
            .map(|one| &one["state"])
            .collect::<Vec<_>>()
    )
}

/// 届かない所の種類。
pub fn kinds(outside: &Value) -> Value {
    let found = list(outside).filter_map(|one| one["kind"].as_str());
    json!(found.collect::<BTreeSet<_>>())
}

/// 語の呼び名の印がある `redact` を、中継役が止めるか、返事を捨てる行。
pub fn fault(name: &str, product: &str, tag: &str, act: Value) -> Value {
    let mut row = json!({"name": name, "product": product, "op": "redact",
                         "contains": format!("訳{tag}")});
    for (key, value) in act.as_object().into_iter().flatten() {
        row[key] = value.clone();
    }
    row
}

/// ACZに、KBPの変化を読ませない行。ACZがKBPの「消した」を先に読むと、自分の `redact` の前に引き渡した分が
/// 消えて、件数の照合で断ることがある。いつも画面の消去がACZに届く順にする。
pub fn unread() -> Value {
    json!({"name": "KBPの変化を読ませない", "product": "kbp", "op": "changes",
        "contains": "--after", "do": "refuse", "code": "unavailable", "times": "all"})
}
