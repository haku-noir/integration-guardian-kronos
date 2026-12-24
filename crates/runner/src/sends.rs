//! 送り直しのシナリオ（S7）。操作の返事が届かないか、保存の前に落ちた後、同じ操作IDで送り直す。
//!
//! 操作ごとに違うのは、用意、渡すもの、残るものだけ。手順は1つにまとめる。

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::actor::list;
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::trial::{Call, Step, Trial};
use crate::wmh::{bare, counted, kind};

#[derive(Clone, Copy, PartialEq)]
pub enum Sent {
    Capture,
    TaskAdd,
    /// 失敗の報告を、作業に対して行う。作業が進行中のまま残り、状態の決まりが2件目を断らない。
    RunReport,
    TaskAccept,
}

/// 用意ができて、いつでも送れるもの。
struct Ready<'t> {
    sent: Sent,
    stage: Stage<'t>,
    /// 報告と受入の、対象の作業。
    on: String,
    words: Vec<String>,
    input: Value,
    op: String,
    /// 用意したものの参照。
    prepared: Vec<String>,
}

/// 残ったもの。
struct Look {
    call: Call,
    /// 数えるものの、参照と、起きたこと。同じものが2回あれば、2つある。
    left: Vec<(String, String)>,
    things: BTreeMap<String, Value>,
    /// 用意したのにちょうど1つないものか、KBPの読み方で答えが食い違うもの。
    odd: Vec<String>,
}

impl Sent {
    fn names(self) -> (&'static str, &'static str) {
        match self {
            Sent::Capture => ("kbp", "capture"),
            Sent::TaskAdd => ("wmh", "task add"),
            Sent::RunReport => ("wmh", "run report"),
            Sent::TaskAccept => ("wmh", "task accept"),
        }
    }

    /// 1回の操作で残るものの名前。
    fn leaves(self, letter: &str) -> Vec<String> {
        let names: &[&str] = match self {
            Sent::Capture => &["entry"],
            Sent::TaskAdd => &["task"],
            Sent::RunReport => &["report", "run", "run（run）"],
            Sent::TaskAccept => &["report（acceptance）"],
        };
        names.iter().map(|n| format!("{letter}:{n}")).collect()
    }

    fn prepare<'t>(self, t: &'t Trial) -> Step<Ready<'t>> {
        let stage = Stage::new(t, self == Sent::Capture)?;
        let mut prepared = vec![stage.lead.clone()];
        let task = json!({
            "title": "架空の作業", "purpose": "架空の目的", "scope": "架空の範囲",
            "conditions": ["架空の条件"], "assignee": stage.lead, "ready": true,
        });
        let mut report = json!({"result": "failed", "summary": "架空の要点", "body": "架空の報告"});
        let mut on = String::new();
        if matches!(self, Sent::RunReport | Sent::TaskAccept) {
            let add = stage.person.ask("wmh", "作業を作る", &["task", "add"]);
            on = first(&stage.change(add.input(task.clone()))?, "task")?;
            let take = &["task", "take", &on];
            stage.change(stage.agent.ask("wmh", "引き受ける", take))?;
            prepared.push(on.clone());
        }
        let mut rev = String::new();
        if self == Sent::TaskAccept {
            report["result"] = json!("succeeded");
            let ask = stage.agent.ask("wmh", "報告する", &["run", "report", &on]);
            let made = stage.change(ask.input(report.clone()))?;
            report = json!({"report": first(&made, "report")?});
            prepared.extend([first(&made, "run")?, first(&made, "report")?]);
            let shown = stage.person.ask("wmh", "作業を読む", &["show", &on]);
            rev = shown.run()?.whole()?["data"]["items"][0]["rev"].to_string();
        }
        let (words, input) = match self {
            Sent::Capture => (vec!["capture"], json!({"body": "架空の気づき"})),
            Sent::TaskAdd => (vec!["task", "add"], task),
            Sent::RunReport => (vec!["run", "report", &on], report),
            Sent::TaskAccept => (vec!["task", "accept", &on, "--expect", &rev], report),
        };
        Ok(Ready {
            sent: self,
            words: words.into_iter().map(str::to_owned).collect(),
            stage,
            on,
            input,
            op: t.id(),
            prepared,
        })
    }

    /// 流す手順。`before` は、保存の前に落ちる場合。
    fn play(self, t: &Trial, before: bool) -> Step<()> {
        let ready = self.prepare(t)?;
        let lost = ready.send("1回目")?;
        let seen = ready.look("1回目の後")?;
        let again = ready.send("送り直し")?;
        let reply = again.reply()?;
        let after = ready.look("送り直しの後")?;

        // Aは1回目の返事（保存の前に落ちたら、送り直しの返事）、Bは送り直しの返事が指すもの。
        let a = if before {
            reply.clone()
        } else {
            lost.real_reply()?
        };
        let names = [("A", &a), ("B", &reply)];
        let one = self.leaves("A");
        let expected = if before { Vec::new() } else { one.clone() };
        t.check("1回目の後", &seen.call, named(&seen.left, &names), expected);
        t.check("送り直しの答え", &again, answer(&reply), "ok");
        t.check("送り直しの後", &after.call, named(&after.left, &names), one);
        let none = || json!([]);
        t.check(
            "送り直しの後の中身",
            &after.call,
            ready.wrong(&after),
            none(),
        );
        t.check("用意と読み方の食い違い", &after.call, after.odd, none());
        if !before {
            t.check("1回目の後の中身", &seen.call, ready.wrong(&seen), none());
            t.check("最初と同じ返事", &again, reply == a, true);
            let mut refs: Vec<&String> = seen.left.iter().map(|(entry, _)| entry).collect();
            refs.retain(|entry| seen.things.get(*entry) != after.things.get(*entry));
            t.check("1回目のものの変化", &after.call, json!(refs), none());
        }
        Ok(())
    }

    /// 保存した後、返事が届かない。守りを外すと、送り直しの操作IDが新しくなる。
    pub fn reply_lost(self, id: &'static str, title: &'static str) -> Scenario {
        let mut row = self.row("操作IDを作り直す", "rewrite_call");
        row["nth"] = json!(2);
        row["args"] = json!({"set": {"--op": "new"}});
        // 受入は、状態の決まりも二重を断るので、残る数は変わらない。答えが変わることで見る。
        let (check, value) = match self {
            Sent::TaskAccept => ("送り直しの答え", json!("conflict")),
            _ => (
                "送り直しの後",
                json!([self.leaves("A"), self.leaves("B")].concat()),
            ),
        };
        let unguarded = Unguarded::new("送り直しの操作IDを新しくする")
            .fault(&["送り直し"], row)
            .falls("最初と同じ返事", false)
            .falls(check, value);
        self.scenario(id, title, false, "drop_reply", unguarded)
    }

    /// 保存の前に落ちる。守りを外すと、保存した後に落ちる。
    pub fn stopped_before(self, id: &'static str, title: &'static str) -> Scenario {
        let unguarded = Unguarded::new("保存の前ではなく、後に落ちる")
            .without("落ちる")
            .fault(&["1回目"], self.row("保存の後に落ちる", "drop_reply"))
            .falls("1回目の後", self.leaves("A"));
        self.scenario(id, title, true, "stop_before", unguarded)
    }

    fn scenario(
        self,
        id: &'static str,
        title: &'static str,
        before: bool,
        act: &str,
        unguarded: Unguarded,
    ) -> Scenario {
        let mut checks = vec!["1回目の後", "送り直しの答え", "送り直しの後"];
        checks.extend(["送り直しの後の中身", "用意と読み方の食い違い"]);
        if !before {
            checks.extend(["1回目の後の中身", "最初と同じ返事", "1回目のものの変化"]);
        }
        let uses = ["wmh", "kbp"];
        Scenario::draft(id, &["IGK-3"], title)
            .uses(if self == Sent::Capture {
                &uses
            } else {
                &uses[..1]
            })
            .fault(&["1回目"], self.row("落ちる", act))
            .checks(&checks)
            .unguarded(unguarded)
            .steps(move |t| self.play(t, before))
    }

    fn row(self, name: &str, act: &str) -> Value {
        let (product, op) = self.names();
        json!({"name": name, "product": product, "op": op, "do": act})
    }
}

impl Ready<'_> {
    fn send(&self, label: &str) -> Step<Call> {
        let words: Vec<&str> = self.words.iter().map(String::as_str).collect();
        let (product, _) = self.sent.names();
        let ask = match self.sent {
            Sent::Capture | Sent::RunReport => self.stage.agent.ask(product, label, &words),
            Sent::TaskAdd | Sent::TaskAccept => self.stage.person.ask(product, label, &words),
        };
        ask.op(&self.op).input(self.input.clone()).run()
    }

    fn look(&self, label: &str) -> Step<Look> {
        let Stage { person, agent, .. } = &self.stage;
        if self.sent == Sent::Capture {
            let entries = person.entries(label, &agent.source())?;
            let odd = entries.split.union(&entries.sources_differ);
            let saved = entries.saved.iter();
            let things = saved
                .map(|(e, (body, source))| (e.clone(), json!({"body": body, "source": source})));
            let created = |e: &String| (e.clone(), "created".to_owned());
            return Ok(Look {
                left: entries.saved.keys().map(created).collect(),
                things: things.collect(),
                odd: odd.cloned().collect(),
                call: entries.links,
            });
        }
        let log = person.log(label, &self.stage.since)?;
        let created = |entry: &str| {
            let mine = log.events.iter().filter(|e| e.on == entry);
            mine.filter(|e| e.kind == "created").count()
        };
        let odd = self.prepared.iter().filter(|entry| created(entry) != 1);
        Ok(Look {
            left: counted(&log.events, &self.prepared),
            odd: odd.cloned().collect(),
            things: log.things,
            call: log.call,
        })
    }

    /// 残ったもののうち、送ったもののとおりでない所。
    fn wrong(&self, look: &Look) -> Vec<String> {
        let Stage {
            lead, admin, agent, ..
        } = &self.stage;
        let given = |key: &str| self.input[key].clone();
        let source = json!(agent.source());
        let by_agent = [
            ("/detail/task", json!(format!("{}@1", self.on))),
            ("/detail/executor", json!(lead)),
            ("/detail/source", source.clone()),
        ];
        let sent = |entry: &str| match (self.sent, kind(entry)) {
            (Sent::Capture, _) => vec![("/body", given("body")), ("/source", source.clone())],
            (Sent::TaskAdd, _) => vec![
                ("/state", json!("ready")),
                ("/title", given("title")),
                ("/detail/purpose", given("purpose")),
                ("/detail/scope", given("scope")),
                ("/detail/conditions/0/text", given("conditions")[0].clone()),
                ("/detail/assignee", json!(lead)),
                ("/detail/requester", json!(admin)),
            ],
            (Sent::RunReport, "run") => [&[("/state", json!("failed"))], &by_agent[..]].concat(),
            (Sent::RunReport, _) => {
                let own = [
                    ("/state", json!("recorded")),
                    ("/detail/result", given("result")),
                    ("/summary", given("summary")),
                    ("/detail/body", given("body")),
                ];
                [&own, &by_agent[..]].concat()
            }
            (Sent::TaskAccept, "report") => vec![("/state", json!("accepted"))],
            (Sent::TaskAccept, _) => vec![
                ("/state", json!("done")),
                ("/detail/acceptance/report", given("report")),
                ("/detail/acceptance/op", json!(self.op)),
                ("/detail/acceptance/decided_by", json!(admin)),
                ("/detail/acceptance/withdrawn", Value::Null),
            ],
        };
        // 受入は、作業の側にも残る。
        let accepted = self.sent == Sent::TaskAccept && !look.left.is_empty();
        let left = look.left.iter().map(|(entry, _)| entry);
        let mut wrong = Vec::new();
        for entry in left.chain(accepted.then_some(&self.on)) {
            let thing = look.things.get(entry).unwrap_or(&Value::Null);
            for (at, value) in sent(entry) {
                let was = thing.pointer(at);
                if was != Some(&value) {
                    wrong.push(format!("{entry} {at}: {was:?}（送ったのは {value}）"));
                }
            }
        }
        wrong
    }
}

/// 変更の返事にある、`of` の種類の、初めの参照。
fn first(reply: &Value, of: &str) -> Step<String> {
    let mut refs = list(&reply["data"]["items"]).filter_map(|item| item["ref"].as_str());
    let found = refs.find(|entry| kind(entry) == of);
    let found = found.ok_or_else(|| format!("返事に {of} がない: {reply}"))?;
    Ok(bare(found).to_owned())
}

/// `ok` か、断りの記号。
pub(crate) fn answer(reply: &Value) -> Value {
    match reply["ok"] == true {
        true => json!("ok"),
        false => reply["error"]["code"].clone(),
    }
}

/// 毎回変わる参照を、どの返事が指すか（A、B）と種類に替えて並べる。どれも指さないものは、
/// 参照のまま残す。
fn named(left: &[(String, String)], replies: &[(&str, &Value)]) -> Vec<String> {
    let points = |reply: &Value, entry: &str| {
        let mut refs = list(&reply["data"]["items"]).filter_map(|item| item["ref"].as_str());
        refs.any(|r| bare(r) == entry)
    };
    let name = |(entry, what): &(String, String)| {
        let known = replies.iter().find(|(_, reply)| points(reply, entry));
        let name = known.map(|(letter, _)| format!("{letter}:{}", kind(entry)));
        let name = name.unwrap_or(entry.clone());
        if what == "created" {
            name
        } else {
            format!("{name}（{what}）")
        }
    };
    let mut names: Vec<String> = left.iter().map(name).collect();
    names.sort();
    names
}

/// 二重の受入は、同じ名前が2つ並ぶ。返事が指さないものは、参照のまま出る。
#[test]
fn doubles_and_strangers_stay_visible() {
    let a = json!({"data": {"items": [{"ref": "wmh:task/1@1"}, {"ref": "wmh:report/1"}]}});
    let left = |rows: &[(&str, &str)]| -> Vec<String> {
        let own = |(e, k): &(&str, &str)| ((*e).to_owned(), (*k).to_owned());
        named(&rows.iter().map(own).collect::<Vec<_>>(), &[("A", &a)])
    };
    let accepted = ("wmh:report/1", "acceptance");
    assert_eq!(left(&[accepted]), Sent::TaskAccept.leaves("A"));
    let twice = left(&[accepted, accepted]);
    assert_eq!(twice, ["A:report（acceptance）", "A:report（acceptance）"]);
    let found = left(&[("wmh:task/1", "created"), ("wmh:report/9", "created")]);
    assert_eq!(found, ["A:task", "wmh:report/9"]);
}
