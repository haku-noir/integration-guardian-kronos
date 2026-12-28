//! 送り直しのシナリオ（S7）。操作の返事が届かないか、保存の前に落ちた後、同じ操作IDで送り直す。
//!
//! 操作ごとに違うのは、用意、渡すもの、残るものだけ。手順は1つにまとめる。

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::actor::{Agent, list};
use crate::adoption::{DRAFT, drafted, revised};
use crate::plan::{Allowed, Unguarded};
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
    /// エージェントの変更案を、利用者が採用する。
    ProposalAccept,
    /// 同じ採用を、ほかのエージェントが、利用者の判断として代わりに記録する。
    ProxyAccept,
    /// 代理で採用した改訂を、利用者が取り消す。知識は、前の内容の新しい版になる。
    ReviewCancel,
    /// 代理の受入を、利用者が取り消す。作業は、受入の前に戻る。
    TaskCancel,
}

/// 変更案を出す呼び出しの名前。
pub(crate) const PROPOSE: [&str; 2] = ["変更案を出す", "改訂を出す"];

/// 代わりに記録するエージェント、その参照、示した発端。
type Proxy<'t> = (Agent<'t>, String, String);

/// 用意した対象と、それに対して送るもの。
struct Proposed<'t> {
    on: String,
    rev: String,
    words: Vec<String>,
    input: Value,
    prepared: Vec<String>,
    proxy: Option<Proxy<'t>>,
}

/// 用意ができて、いつでも送れるもの。
struct Ready<'t> {
    sent: Sent,
    stage: Stage<'t>,
    /// 報告と受入の、対象の作業か、採用か取り消しの、対象の変更案。
    on: String,
    /// 受入と採用の前に見た、`on` の更新番号。
    rev: String,
    words: Vec<String>,
    input: Value,
    op: String,
    /// 用意したものの参照。
    prepared: Vec<String>,
    proxy: Option<Proxy<'t>>,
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
            Sent::ProposalAccept | Sent::ProxyAccept => ("kbp", "proposal accept"),
            Sent::ReviewCancel => ("kbp", "review"),
            Sent::TaskCancel => ("wmh", "review"),
        }
    }

    /// KBPの変更案を使うか。使うなら、出すときの呼び出しの名前。
    fn proposes(self) -> &'static [&'static str] {
        match self {
            Sent::ProposalAccept | Sent::ProxyAccept => &PROPOSE[..1],
            Sent::ReviewCancel => &PROPOSE,
            _ => &[],
        }
    }

    /// 1回の操作で残るものの名前。取り消しでは、用意したものも入る。
    fn leaves(self, letter: &str) -> Vec<String> {
        let names: &[&str] = match self {
            Sent::Capture => &["entry"],
            Sent::TaskAdd => &["task"],
            Sent::RunReport => &["report", "run", "run（run）"],
            Sent::TaskAccept => &["report（acceptance）"],
            Sent::ProposalAccept | Sent::ProxyAccept => &["knowledge", "proposal（accepted）"],
            // 代理の受入と、その取り消し。
            Sent::TaskCancel => &["report（acceptance）", "report（acceptance）"],
            // 初めの版、代理で採用した改訂、戻した版。
            Sent::ReviewCancel => &[
                "knowledge",
                "knowledge",
                "knowledge",
                "proposal（accepted、取り消し済み）",
            ],
        };
        names.iter().map(|n| format!("{letter}:{n}")).collect()
    }

    fn prepare<'t>(self, t: &'t Trial) -> Step<Ready<'t>> {
        let stage = Stage::new(t, self.names().0 == "kbp")?;
        let made = match self.proposes() {
            [] => self.record(&stage, "")?,
            _ => self.propose(&stage, "")?,
        };
        Ok(Ready {
            sent: self,
            stage,
            on: made.on,
            rev: made.rev,
            words: made.words,
            input: made.input,
            op: t.id(),
            prepared: made.prepared,
            proxy: made.proxy,
        })
    }

    /// 変更案を使わないものの用意。`name` は、呼び出しの名前の頭に付ける。
    fn record<'t>(self, stage: &Stage<'t>, name: &str) -> Step<Proposed<'t>> {
        let at = |label: &str| format!("{name}{label}");
        let mut prepared = vec![stage.lead.clone()];
        let task = json!({
            "title": "架空の作業", "purpose": "架空の目的", "scope": "架空の範囲",
            "conditions": ["架空の条件"], "assignee": stage.lead, "ready": true,
        });
        let mut report = json!({"result": "failed", "summary": "架空の要点", "body": "架空の報告"});
        let mut on = String::new();
        let accepts = matches!(self, Sent::TaskAccept | Sent::TaskCancel);
        if self == Sent::RunReport || accepts {
            let add = stage.person.ask("wmh", &at("作業を作る"), &["task", "add"]);
            on = first(&stage.change(add.input(task.clone()))?, "task")?;
            let take = &["task", "take", &on];
            stage.change(stage.agent.ask("wmh", &at("引き受ける"), take))?;
            prepared.push(on.clone());
        }
        let mut rev = String::new();
        if accepts {
            report["result"] = json!("succeeded");
            let ask = stage
                .agent
                .ask("wmh", &at("報告する"), &["run", "report", &on]);
            let made = stage.change(ask.input(report.clone()))?;
            report = json!({"report": first(&made, "report")?});
            prepared.extend([first(&made, "run")?, first(&made, "report")?]);
            let shown = stage.person.ask("wmh", &at("作業を読む"), &["show", &on]);
            rev = shown.run()?.whole()?["data"]["items"][0]["rev"].to_string();
        }
        let (words, mut input) = match self {
            Sent::Capture => (vec!["capture"], json!({"body": "架空の気づき"})),
            Sent::TaskAdd => (vec!["task", "add"], task),
            Sent::RunReport => (vec!["run", "report", &on], report),
            _ if accepts => (vec!["task", "accept", &on, "--expect", &rev], report),
            _ => return Err("用意の書き方がない".into()),
        };
        let mut words: Vec<String> = words.into_iter().map(str::to_owned).collect();
        if self == Sent::TaskCancel {
            // 実行した担当とは別にして、自分の結果の受入にならないようにする。
            let (agent, other, _) = recorder(stage, name, &mut words)?;
            let ask = agent.ask("wmh", &at("代理の受入"), &strs(&words));
            stage.change(ask.input(input))?;
            let record = waiting_one(stage, "wmh", &at("代理の記録を読む"), &on)?;
            (words, input) = (vec!["review".to_owned()], cancel(&record));
            prepared.push(other);
        }
        Ok(Proposed {
            on,
            rev,
            words,
            input,
            prepared,
            proxy: None,
        })
    }

    /// 変更案を使うものの用意。`name` は、呼び出しの名前の頭に付ける。
    fn propose<'t>(self, stage: &Stage<'t>, name: &str) -> Step<Proposed<'t>> {
        let at = |label: &str| format!("{name}{label}");
        let add = |label: &str, text: &str| stage.proposal(&at(label), text);
        let accept = |(on, rev): &(String, String)| {
            let words = ["proposal", "accept", &format!("{on}@1"), "--expect", rev];
            words.map(str::to_owned).to_vec()
        };
        let mut input = json!({"note": "架空の一言"});
        let mut target = add(PROPOSE[0], DRAFT)?;
        if self == Sent::ReviewCancel {
            let first = stage.accepted(&at("初めの採用"), &target)?;
            target = add(PROPOSE[1], &revised(&format!("{first}@1")))?;
        }
        let mut words = accept(&target);
        let mut proxy = None;
        if self != Sent::ProposalAccept {
            // 変更案を書いた担当とは別にして、書いた人と記録した人の取り違えを見つける。
            proxy = Some(recorder(stage, name, &mut words)?);
        }
        if let Some((agent, ..)) = proxy.as_ref().filter(|_| self == Sent::ReviewCancel) {
            let ask = agent.ask("kbp", &at("代理の採用"), &strs(&words));
            stage.change(ask.input(input))?;
            let record = waiting_one(stage, "kbp", &at("代理の記録を読む"), &target.0)?;
            (words, input) = (vec!["review".to_owned()], cancel(&record));
        }
        Ok(Proposed {
            on: target.0,
            rev: target.1,
            words,
            input,
            prepared: Vec::new(),
            proxy,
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
        // 受入、採用、取り消しは、状態の決まりも二重を断るので、残る数は変わらない。答えが変わることで見る。
        let (check, value) = match self {
            Sent::TaskAccept | Sent::ProposalAccept | Sent::ProxyAccept => {
                ("送り直しの答え", json!("conflict"))
            }
            Sent::ReviewCancel | Sent::TaskCancel => ("送り直しの答え", json!("blocked")),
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
        let mut draft = Scenario::draft(id, &["IGK-3"], title);
        for at in self.proposes() {
            draft = draft.allow(proposing(at));
        }
        draft
            .uses(if self.names().0 == "kbp" {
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
        let words = strs(&self.words);
        let (product, _) = self.sent.names();
        let ask = match (self.sent, &self.proxy) {
            (Sent::ProxyAccept, Some((agent, ..))) => agent.ask(product, label, &words),
            (Sent::Capture | Sent::RunReport, _) => self.stage.agent.ask(product, label, &words),
            _ => self.stage.person.ask(product, label, &words),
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
        if !self.sent.proposes().is_empty() {
            let now = person.adopted(label, &self.on, &self.rev)?;
            let mut left = now.left;
            if self.sent == Sent::ReviewCancel {
                left.extend(self.turns(label)?);
            }
            return Ok(Look {
                call: now.call,
                left,
                things: now.things,
                odd: now.split,
            });
        }
        let before = std::slice::from_ref(&self.stage.admin);
        let log = person.log(label, &self.stage.since, before)?;
        let created = |entry: &str| {
            let mine = log.events.iter().filter(|e| e.on == entry);
            mine.filter(|e| e.kind == "created").count()
        };
        let odd = self.prepared.iter().filter(|entry| created(entry) != 1);
        let mut left = counted(&log.events, &self.prepared);
        if self.sent == Sent::TaskCancel {
            left.extend(self.turns(label)?);
        }
        Ok(Look {
            left,
            odd: odd.cloned().collect(),
            things: log.things,
            call: log.call,
        })
    }

    /// 利用者の番に残る、代理の記録。取り消した後も残れば、余分なものとして出る。
    fn turns(&self, label: &str) -> Step<Vec<(String, String)>> {
        let (product, label) = (self.sent.names().0, format!("{label}の番"));
        let waits = waiting(&self.stage, product, &label, &self.on)?;
        let row = |_: &Value| (self.on.clone(), "inbox".to_owned());
        Ok(waits.iter().map(row).collect())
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
        let (recorder, told) = match &self.proxy {
            Some((_, recorder, source)) => (recorder, json!(source)),
            None => (admin, Value::Null),
        };
        let by_proxy = [
            ("/decisions/0/decided_by", json!(admin)),
            ("/decisions/0/recorded_by", json!(recorder)),
            ("/decisions/0/source", told),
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
            (Sent::ProposalAccept | Sent::ProxyAccept, "knowledge") => drafted(),
            // 中身は、改訂の前と同じ。
            (Sent::ReviewCancel, "knowledge") => {
                [&[("/version", json!(3))], &drafted()[..]].concat()
            }
            (Sent::ReviewCancel, _) => [
                &[
                    ("/state", json!("returned")),
                    ("/decisions/0/proxy", json!("rejected")),
                    ("/decisions/0/withdrawn/op", json!(self.op)),
                    ("/decisions/0/withdrawn/decided_by", json!(admin)),
                    ("/decisions/0/withdrawn/recorded_by", json!(admin)),
                    ("/decisions/0/withdrawn/reason", json!("架空の訳")),
                ],
                &by_proxy[..],
            ]
            .concat(),
            (Sent::ProposalAccept | Sent::ProxyAccept, _) => {
                let proxy = self.proxy.as_ref().map(|_| "unreviewed");
                let own = [
                    ("/state", json!("accepted")),
                    ("/decisions/0/proxy", json!(proxy)),
                    ("/decisions/0/op", json!(self.op)),
                    ("/decisions/0/reason", given("note")),
                    ("/decisions/0/withdrawn", Value::Null),
                ];
                [&own, &by_proxy[..]].concat()
            }
            (Sent::TaskCancel, "report") => vec![("/state", json!("pending"))],
            (Sent::TaskCancel, _) => vec![
                ("/state", json!("in_review")),
                ("/detail/acceptance", Value::Null),
            ],
            (Sent::TaskAccept, "report") => vec![("/state", json!("accepted"))],
            // 取り消すと `acceptance` そのものが `null` になるので、中身があれば、取り消されていない。
            (Sent::TaskAccept, _) => vec![
                ("/state", json!("done")),
                ("/detail/acceptance/report", given("report")),
                ("/detail/acceptance/op", json!(self.op)),
                ("/detail/acceptance/decided_by", json!(admin)),
            ],
        };
        // 受入は、作業の側にも残る。
        let accepted = matches!(self.sent, Sent::TaskAccept | Sent::TaskCancel);
        let accepted = accepted && !look.left.is_empty();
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

/// 変更案を出す呼び出しで、出ると分かっている違反。
pub(crate) fn proposing(at: &'static str) -> Allowed {
    Allowed {
        at,
        count: 1,
        product: "kbp",
        op: "",
        kind: "unknown_op",
        reason: "KBPだけが持つ操作（proposal add・revise）で、約束の一覧にない",
    }
}

/// 資料を足す呼び出しで、出ると分かっている違反。
pub(crate) fn sourcing(at: &'static str) -> Allowed {
    Allowed {
        reason: "KBPだけが持つ操作（source add・version）で、約束の一覧にない",
        ..proposing(at)
    }
}

/// 代理で採用した変更案か、受け入れた作業と、それを取り消す `review` に渡す項目。
pub(crate) fn to_cancel(stage: &Stage, product: &str, name: &str) -> Step<(String, Value)> {
    let made = match product {
        "kbp" => Sent::ReviewCancel.propose(stage, name)?,
        _ => Sent::TaskCancel.record(stage, name)?,
    };
    Ok((made.on, made.input))
}

/// 利用者が受け入れる作業か、採用する変更案。返すのは、対象、呼び出しの引数、渡す項目。
pub(crate) fn to_accept(stage: &Stage, product: &str, name: &str) -> Step<(String, String, Value)> {
    let made = match product {
        "kbp" => Sent::ProposalAccept.propose(stage, name)?,
        _ => Sent::TaskAccept.record(stage, name)?,
    };
    Ok((made.on, made.words.join(" "), made.input))
}

fn cancel(record: &Value) -> Value {
    json!({"items": [{"record": record, "action": "cancel", "reason": "架空の訳"}]})
}

/// 代わりに記録する担当を作り、`words` に、判断した人と発端を足す。
fn recorder<'t>(stage: &Stage<'t>, name: &str, words: &mut Vec<String>) -> Step<Proxy<'t>> {
    let label = format!("{name}記録する担当");
    let ask = stage.person.ask("wmh", &label, &["actor", "add"]);
    let other = json!({"name": "記録する担当", "kind": "agent"});
    let other = first(&stage.change(ask.input(other))?, "actor")?;
    let source = format!("acz:thread/{}#turn=7", stage.t.id());
    let given = ["--decided-by", &stage.admin, "--source", &source];
    words.extend(given.map(str::to_owned));
    Ok((stage.t.agent("claude", &other)?, other, source))
}

/// 利用者の `inbox` にある、`on` の代理の記録。
fn waiting(stage: &Stage, product: &'static str, label: &str, on: &str) -> Step<Vec<Value>> {
    let ask = stage.person.ask(product, label, &["inbox"]);
    let reply = ask.run()?.whole()?;
    let on = |item: &&Value| item["ref"].as_str().map(bare) == Some(on);
    let mut items: Vec<Value> = list(&reply["data"]["items"]).filter(on).cloned().collect();
    items.retain(|item| item["kind"] == "proxy_review");
    Ok(items)
}

/// ちょうど1つある、`on` の代理の記録の番号。
fn waiting_one(stage: &Stage, product: &'static str, label: &str, on: &str) -> Step<Value> {
    match &waiting(stage, product, label, on)?[..] {
        [one] => Ok(one["record"].clone()),
        waits => Err(format!("代理の記録が、inbox にちょうど1つない: {waits:?}")),
    }
}

fn strs(words: &[String]) -> Vec<&str> {
    words.iter().map(String::as_str).collect()
}

/// 変更の返事にある、`of` の種類の、初めの参照。
pub(crate) fn first(reply: &Value, of: &str) -> Step<String> {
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
