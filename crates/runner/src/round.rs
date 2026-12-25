//! 仕事の始めから終わりまでの流れ（S1）。依頼の文と版、人と担当の番が、途中で崩れないか。

use std::cell::RefCell;

use serde_json::{Value, json};

use crate::actor::{Agent, list};
use crate::plan::Unguarded;
use crate::restore::{NONE, stopped, told};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::first;
use crate::trial::{Call, Step, Trial};
use crate::wmh::bare;

const CONDITIONS: [&str; 2] = ["架空の条件の一", "架空の条件の二"];

pub fn all() -> Vec<Scenario> {
    vec![round(), changed(), withdrawn(), direct()]
}

/// 条件が初めの `count` 個の依頼。
fn request(count: usize) -> Value {
    json!({"title": "架空の作業", "purpose": "架空の目的", "scope": "架空の範囲",
           "out_of_scope": "架空の対象外", "conditions": &CONDITIONS[..count]})
}

/// `on` を開いたときの、[`request`] の文。版、変わったか、目的、対象外、条件。
fn asked(on: &str, changed: bool, count: usize) -> Value {
    let request = request(count);
    let [purpose, out, conditions] =
        ["purpose", "out_of_scope", "conditions"].map(|key| &request[key]);
    json!([on, changed, purpose, out, conditions])
}

/// 流れの途中で作ったものに、名前を付けて読む。
pub(crate) struct Story<'t> {
    pub(crate) stage: Stage<'t>,
    /// 毎回変わる参照と、その名前。
    names: RefCell<Vec<(String, &'static str)>>,
}

impl<'t> Story<'t> {
    pub(crate) fn new(t: &'t Trial, with_kbp: bool) -> Step<Story<'t>> {
        let stage = Stage::new(t, with_kbp)?;
        let names = RefCell::new(vec![(stage.admin.clone(), "利用者")]);
        Ok(Story { stage, names })
    }

    /// 利用者の変更。`words` は、空白で区切る。
    pub(crate) fn user(&self, label: &str, words: &str, input: Value) -> Step<Value> {
        let words: Vec<&str> = words.split(' ').collect();
        self.stage
            .change(self.stage.person.ask("wmh", label, &words).input(input))
    }

    /// エージェントの変更。
    pub(crate) fn by(&self, agent: &Agent, label: &str, words: &str, input: Value) -> Step<Value> {
        let words: Vec<&str> = words.split(' ').collect();
        self.stage
            .change(agent.ask("wmh", label, &words).input(input))
    }

    /// 条件が1つの目標を作り、始める。
    fn goal(&self, assignee: &str) -> Step<String> {
        let goal = json!({"title": "架空の目標", "outcome": "架空の結果", "assignee": assignee,
                          "criteria": [{"text": "架空の達成条件"}]});
        let goal = self.made(&self.user("目標", "goal add", goal)?, "goal", "目標")?;
        self.user("目標を始める", &format!("goal start {goal}"), json!({}))?;
        Ok(goal)
    }

    /// 変更の返事にある、`kind` の種類の参照。後の値では `name` で示す。
    pub(crate) fn made(&self, reply: &Value, kind: &str, name: &'static str) -> Step<String> {
        let entry = first(reply, kind)?;
        self.name(&entry, name);
        Ok(entry)
    }

    /// 後の値では、`entry` を `name` で示す。
    pub(crate) fn name(&self, entry: &str, name: &'static str) {
        self.names.borrow_mut().push((entry.to_owned(), name));
    }

    /// 参照を名前に替えた文。知らない参照は、そのまま残る。
    pub(crate) fn name_in(&self, text: &str) -> String {
        let names = self.names.borrow();
        let known = names.iter();
        known.fold(text.to_owned(), |t, (entry, name)| t.replace(entry, name))
    }

    fn named(&self, value: &Value) -> Value {
        let text = self.name_in(&value.to_string());
        text.parse().expect("名前に、JSONを壊す字はない")
    }

    /// 開いた作業の文を、[`asked`] と同じ形にする。
    fn words(&self, on: &Value, changed: &Value, [purpose, out, conditions]: [&Value; 3]) -> Value {
        let conditions: Vec<&Value> = list(conditions).map(|one| &one["text"]).collect();
        self.named(&json!([on, changed, purpose, out, conditions]))
    }

    /// 目標の、初めの条件のID。
    fn criterion(&self, goal: &str) -> Step<Value> {
        let (_, item) = self.show("目標の条件を読む", goal)?;
        Ok(item["detail"]["criteria"][0]["id"].clone())
    }

    /// 担当に届いた文。
    fn brief(&self, label: &str, on: &str) -> Step<Value> {
        let call = self.stage.agent.ask("wmh", label, &["brief", on]).run()?;
        let data = &call.whole()?["data"];
        let part = |key: &str, of: &str| &data["sections"][key][of];
        let (purpose, out) = (part("purpose", "text"), part("out_of_scope", "text"));
        let words = [purpose, out, part("conditions", "items")];
        Ok(self.words(&data["ref"], &data["changed"], words))
    }

    /// 利用者が開いた対象の全体。
    pub(crate) fn show(&self, label: &str, on: &str) -> Step<(Call, Value)> {
        let call = self.stage.person.ask("wmh", label, &["show", on]).run()?;
        let item = call.whole()?["data"]["items"][0].clone();
        Ok((call, item))
    }

    /// 利用者が開いた作業の文。
    fn shown(&self, label: &str, on: &str) -> Step<Value> {
        let (_, item) = self.show(label, on)?;
        let on = json!(format!("{}@{}", bare(on), item["version"]));
        let words = ["purpose", "out_of_scope", "conditions"].map(|key| &item["detail"][key]);
        Ok(self.words(&on, &item["changed"], words))
    }

    /// 利用者の番の全部と、初めのものの更新番号。
    fn inbox(&self, label: &str) -> Step<(Call, Value, String)> {
        let call = self.stage.person.ask("wmh", label, &["inbox"]).run()?;
        let items = &call.whole()?["data"]["items"];
        let rows = list(items).map(|one| json!([one["kind"], one["ref"], one["old_version"]]));
        let rows = self.named(&rows.collect());
        Ok((call, rows, items[0]["rev"].to_string()))
    }

    /// 担当の番の全部。版、状態、始められるか、始められない理由。
    fn next(&self, label: &str) -> Step<Value> {
        let call = self.stage.agent.ask("wmh", label, &["next"]).run()?;
        let reply = call.whole()?;
        let rows = list(&reply["data"]["tasks"]).map(|one| {
            let why: Vec<&Value> = list(&one["reasons"]).map(|why| &why["code"]).collect();
            json!([one["ref"], one["state"], one["can_start"], why])
        });
        Ok(self.named(&rows.collect()))
    }

    /// 報告と受入が指す版の文。受入には、今の条件も満たすと示したかも付ける。
    fn pointed(&self, reports: &[&str], task: &str) -> Step<(Call, Value)> {
        let mut rows = Vec::new();
        let mut row = |report: &Value, meets: &Value, on: &str| {
            let words = self.shown(&format!("指す版{}", rows.len() + 1), on)?;
            rows.push(json!([self.named(report), meets, words]));
            Step::Ok(())
        };
        for (index, report) in reports.iter().enumerate() {
            let (_, item) = self.show(&format!("報告{}を開く", index + 1), report)?;
            let on = item["detail"]["task"].as_str().unwrap_or_default();
            row(&json!(report), &Value::Null, on)?;
        }
        let (call, item) = self.show("受入を開く", task)?;
        let accepted = &item["detail"]["acceptance"];
        let on = format!("{task}@{}", accepted["task_version"]);
        row(&accepted["report"], &accepted["meets_current"], &on)?;
        Ok((call, json!(rows)))
    }
}

/// 答えと、知らせの記号。
fn warned(call: &Call) -> Step<Value> {
    let reply = call.reply()?;
    let codes: Vec<&Value> = list(&reply["warnings"]).map(|one| &one["code"]).collect();
    Ok(json!([told(call), codes]))
}

/// 頭の番号は、確かめる決まり。どちらの守りを外して落ちたかが、名前で分かる。
const ROUND: [&str; 7] = [
    "IGK-2：担当に届く文",
    "IGK-2：利用者が開く文",
    "IGK-7：利用者の番",
    "IGK-7：担当の番",
    "IGK-2：報告と受入が指す文",
    "IGK-7：達成の答え",
    "IGK-7：残った判断",
];

type Rows<T> = &'static [(&'static str, T)];
/// 段の名前、利用者の番（種類と対象）、担当の番（作業の状態と、始められない理由）。
type Turns = (
    &'static str,
    Rows<&'static str>,
    Rows<&'static [&'static str]>,
);
const STAGES: [Turns; 10] = [
    ("依頼", &[], &[("ready", &["not_taken"])]),
    ("引き受け", &[], &[("in_progress", &[])]),
    (
        "待ち",
        &[("question_decide", "問い@1")],
        &[("in_progress", &["question"])],
    ),
    ("回答", &[], &[("in_progress", &[])]),
    ("報告", REVIEW, IN_REVIEW),
    ("差し戻し", &[], &[("in_progress", &[])]),
    ("再報告", REVIEW, IN_REVIEW),
    ("受入", &[], &[]),
    ("評価", JUDGE, &[]),
    ("達成", &[], &[]),
];
const REVIEW: Rows<&str> = &[("task_review", "作業@1")];
const IN_REVIEW: Rows<&[&str]> = &[("in_review", &["in_review"])];
const JUDGE: Rows<&str> = &[("goal_judge", "目標@1")];

/// 見る所（[`ROUND`] の初めの4つ）ごとに、段の名前と値を並べたもの。
type Table<const N: usize> = [Vec<Value>; N];

fn add<const N: usize>(table: &mut Table<N>, at: &str, told: [Value; N]) {
    for (rows, told) in table.iter_mut().zip(told) {
        rows.push(json!([at, told]));
    }
}

/// `fallen` は、守りを外したときの値。
fn stages(fallen: bool) -> Table<4> {
    let mut table = Table::default();
    for (at, user, worker) in STAGES {
        let count = [2, 1][usize::from(fallen && at == "依頼")];
        let user = [user, JUDGE][usize::from(fallen && at == "達成")];
        // 古い版の報告かは、受入の番にだけある。
        let old = |kind| (kind == "task_review").then_some(false);
        let user = user.iter().map(|(kind, on)| json!([kind, on, old(*kind)]));
        let worker = worker.iter();
        let worker = worker.map(|(state, why)| json!(["作業@1", state, why.is_empty(), why]));
        let words = |count| asked("作業@1", false, count);
        let told = [words(count), words(2), user.collect(), worker.collect()];
        add(&mut table, at, told);
    }
    table
}

/// 誰が、何を決め、何回残ったか。目標では、始めたことも数える。
fn decided(achieved: bool) -> Value {
    let goal = [json!([null, "active", 1]), json!(["利用者", "achieved", 2])];
    json!([
        ["利用者", 2, 1],
        ["利用者", "架空の訳", 1],
        ["利用者", "報告二", 1],
        goal[usize::from(achieved)]
    ])
}

/// 目標から達成まで。どの段でも依頼の文が変わらず、人と担当の番が出て、決めると消える。
fn round() -> Scenario {
    let title = "目標、依頼、問い、報告、差し戻し、受入、達成を、続けて行う";
    let one = "$.data.sections.conditions.items[1]";
    let hide = json!({"name": "条件を1つ隠す", "product": "wmh", "op": "brief",
                      "do": "rewrite_reply", "remove": [one]});
    let stop = json!({"name": "達成を止める", "product": "wmh", "op": "goal achieve",
                      "do": "stop_before"});
    let [brief, _, turns, _] = stages(true);
    let about = "担当に届く条件を1つ隠す（IGK-2）。達成を、保存の前に止める（IGK-7）";
    let unguarded = Unguarded::new(about)
        .fault(&["依頼の、届く文"], hide)
        .fault(&["達成を決める"], stop)
        .falls(ROUND[0], brief)
        .falls(ROUND[2], turns)
        .falls(ROUND[5], NONE)
        .falls(ROUND[6], decided(false));
    let draft = Scenario::draft("S1-round", &["IGK-2", "IGK-7"], title).uses(&["wmh"]);
    let guarded = draft.checks(&ROUND).unguarded(unguarded);
    guarded.steps(play_round)
}

fn play_round(t: &Trial) -> Step<()> {
    let story = Story::new(t, false)?;
    let Stage {
        person,
        agent,
        lead: worker,
        admin,
        since,
        ..
    } = &story.stage;
    let lead = json!({"name": "架空のリード", "kind": "agent"});
    let lead_ref = first(&story.user("リード", "actor add", lead)?, "actor")?;
    let lead = &t.agent("claude", &lead_ref)?;
    let give = |label, on: &str, right| {
        let given = json!({"right": right, "to": lead_ref});
        story.user(label, &format!("grant give {on}"), given)
    };
    let mut table = Table::default();
    let mut look = |at: &str, task: &str| {
        let (_, turn, rev) = story.inbox(&format!("{at}の、利用者の番"))?;
        let found = [
            story.brief(&format!("{at}の、届く文"), task)?,
            story.shown(&format!("{at}の、開く文"), task)?,
            turn,
            story.next(&format!("{at}の、担当の番"))?,
        ];
        add(&mut table, at, found);
        Step::Ok(rev)
    };

    let goal = &story.goal(&lead_ref)?;
    give("起票を任せる", goal, "plan")?;
    let mut task = request(2);
    (task["assignee"], task["requester"]) = (json!(worker), json!(admin));
    task["goals"] = json!([goal]);
    let task = story.by(lead, "起票する", "task add", task)?;
    let task = &story.made(&task, "task", "作業")?;
    give("作業を任せる", task, "manage")?;
    story.by(lead, "依頼する", &format!("task ready {task}"), json!({}))?;
    look("依頼", task)?;
    story.by(agent, "引き受ける", &format!("task take {task}"), json!({}))?;
    look("引き受け", task)?;

    let question = json!({"kind": "decide", "to": admin, "title": "架空の問い",
                          "text": "どちらか", "links": [task],
                          "options": [{"label": "一"}, {"label": "二"}]});
    let question = story.by(agent, "尋ねる", "question ask", question)?;
    let question = &story.made(&question, "question", "問い")?;
    let wait = json!({"kind": "question", "on": question, "blocks": true});
    story.by(agent, "待つ", &format!("task wait {task}"), wait)?;
    let rev = look("待ち", task)?;
    let words = format!("question conclude {question} --expect {rev}");
    story.user("答える", &words, json!({"choice": 2}))?;
    look("回答", task)?;

    let report = |label, name| {
        let report = json!({"result": "succeeded", "summary": "架空の要点", "body": name});
        let made = story.by(agent, label, &format!("run report {task}"), report)?;
        story.made(&made, "report", name)
    };
    let one = &report("報告する", "報告一")?;
    let rev = look("報告", task)?;
    let words = format!("task return {task} --expect {rev}");
    story.user("差し戻す", &words, json!({"reason": "架空の訳"}))?;
    look("差し戻し", task)?;
    let two = &report("直して報告する", "報告二")?;
    let rev = look("再報告", task)?;
    let words = format!("task accept {task} --expect {rev}");
    story.user("受け入れる", &words, json!({"report": two}))?;
    look("受入", task)?;

    let one_met = story.criterion(goal)?;
    let met = json!({"criterion": one_met, "result": "met", "evidence": [two]});
    story.by(lead, "評価する", &format!("goal assess {goal}"), met)?;
    let rev = look("評価", task)?;
    let words = ["goal", "achieve", goal, "--expect", &rev];
    let achieved = person.ask("wmh", "達成を決める", &words).op(&t.id());
    let achieved = achieved.input(json!({})).run()?;
    t.check(ROUND[5], &achieved, told(&achieved), "ok");
    look("達成", task)?;

    let (opened, pointed) = story.pointed(&[one, two], task)?;
    let words = asked("作業@1", false, 2);
    let rows = [("報告一", None), ("報告二", None), ("報告二", Some(false))];
    let rows = rows.map(|(report, meets)| json!([report, meets, words]));
    t.check(ROUND[4], &opened, pointed, json!(rows));
    for ((name, rows), expected) in ROUND.iter().zip(table).zip(stages(false)) {
        t.check(name, &opened, rows, expected);
    }
    let log = person.log("終わり", since, std::slice::from_ref(admin))?;
    // 受入の中身は作業に、起きたことは報告に残る。
    let row = |on: &str, by: &str, what: &str, (of, kind): (&str, &str)| {
        let thing = log.things.get(on).unwrap_or(&Value::Null);
        let times = log.events.iter().filter(|e| e.on == of && e.kind == kind);
        let read = |at| thing.pointer(at).unwrap_or(&Value::Null);
        let by = format!("/detail/{by}/decided_by");
        story.named(&json!([read(&by), read(what), times.count()]))
    };
    let (returned, accepted) = ("/detail/returned/reason", "/detail/acceptance/report");
    let (choice, state) = ("/detail/conclusion/choice", "state");
    let left = json!([
        row(question, "conclusion", choice, (question, state)),
        row(one, "returned", returned, (one, "acceptance")),
        row(task, "acceptance", accepted, (two, "acceptance")),
        row(goal, "achievement", "/state", (goal, state)),
    ]);
    t.check(ROUND[6], &log.call, left, decided(true));
    Ok(())
}

const CHANGED: [&str; 6] = [
    "担当に届く文",
    "報告の答えと知らせ",
    "利用者の番",
    "そのまま受け入れる答え",
    "今の条件も満たすと示した答えと知らせ",
    "報告と受入が指す文",
];

/// 担当が引き受けた後に、条件が増える。担当にも利用者にも見え、黙っては受け入れられない。
fn changed() -> Scenario {
    let title = "担当が始めた後に利用者が条件を足し、担当が古い版のまま報告する";
    let hide = |name, op, nth, at: &str| {
        json!({"name": name, "product": "wmh", "op": op, "nth": nth,
               "do": "rewrite_reply", "set": {at: false}})
    };
    let briefs = |changed| {
        let read = |changed| asked("作業@1", changed, 1);
        json!([read(false), read(changed), asked("作業@2", false, 2)])
    };
    let turns = |old: bool| json!([[["task_review", "作業@2", old]], []]);
    let unguarded = Unguarded::new("版が変わったことを、担当にも利用者にも見せない")
        .fault(
            &["足した後の版1"],
            hide("変化を隠す", "brief", 2, "$.data.changed"),
        )
        .fault(
            &["報告の後の番"],
            hide("印を隠す", "inbox", 1, "$.data.items[0].old_version"),
        )
        .falls(CHANGED[0], briefs(false))
        .falls(CHANGED[2], turns(false));
    let draft = Scenario::draft("S1-changed", &["IGK-2"], title).uses(&["wmh"]);
    draft.checks(&CHANGED).unguarded(unguarded).steps(move |t| {
        let story = Story::new(t, false)?;
        let Stage {
            person,
            agent,
            lead,
            ..
        } = &story.stage;
        let mut task = request(1);
        (task["assignee"], task["ready"]) = (json!(lead), json!(true));
        let task = story.user("頼む", "task add", task)?;
        let task = &story.made(&task, "task", "作業")?;
        story.by(agent, "引き受ける", &format!("task take {task}"), json!({}))?;
        let run = story.by(agent, "始める", &format!("run start {task}"), json!({}))?;
        let run = first(&run, "run")?;

        let read = format!("{task}@1");
        let before = story.brief("足す前の版1", &read)?;
        let more = json!({"conditions": CONDITIONS, "reason": "架空の訳"});
        story.user("条件を足す", &format!("task edit {task}"), more)?;
        let after = story.brief("足した後の版1", &read)?;
        let told_now = json!([before, after, story.brief("足した後の今の版", task)?]);

        let report = json!({"result": "succeeded", "summary": "架空の要点", "body": "架空の報告"});
        let ask = agent.ask("wmh", "報告する", &["run", "report", &run]);
        let sent = ask.op(&t.id()).input(report).run()?;
        t.check(CHANGED[0], &sent, told_now, briefs(true));
        let older = json!(["ok", ["older_version"]]);
        t.check(CHANGED[1], &sent, warned(&sent)?, older.clone());
        let report = &story.made(&sent.reply()?, "report", "報告")?;

        let (seen, turn, rev) = story.inbox("報告の後の番")?;
        let accept = |label, meets: bool| {
            let ask = person.ask("wmh", label, &["task", "accept", task, "--expect", &rev]);
            let input = json!({"report": report, "meets_current": meets});
            ask.op(&t.id()).input(input).run()
        };
        let refused = accept("そのまま受け入れる", false)?;
        t.check(CHANGED[3], &refused, told(&refused), "blocked");
        let accepted = accept("満たすと示して受け入れる", true)?;
        t.check(CHANGED[4], &accepted, warned(&accepted)?, older);
        let turn = json!([turn, story.inbox("受け入れた後の番")?.1]);
        t.check(CHANGED[2], &seen, turn, turns(true));

        // 報告は、担当が読んだ版のまま。受入は、利用者が見た今の版に付く。
        let (opened, pointed) = story.pointed(&[report], task)?;
        let expected = json!([
            ["報告", null, asked("作業@1", true, 1)],
            ["報告", true, asked("作業@2", false, 2)]
        ]);
        t.check(CHANGED[5], &opened, pointed, expected);
        Ok(())
    })
}

const WITHDRAWN: [&str; 7] = [
    "取り消した答えと、知らせ",
    "報告",
    "作業と受入",
    "目標の条件と、確かめ直す訳",
    "利用者の番",
    "担当の番",
    "報告の履歴",
];

/// [`WITHDRAWN`] の値。取り消した答え、見る所ごとの前と後、報告の履歴。
fn withdrawal(done: bool) -> [Value; 7] {
    let (accepted, taken) = (["pending", "accepted"], ["accepted", "returned"]);
    let before = [
        json!(["accepted", null, null]),
        json!(["done", "報告"]),
        json!(["met", []]),
        json!([["goal_judge", "目標@1", null]]),
        json!([]),
    ];
    let after = [
        json!(["returned", "withdrawn", "架空の訳"]),
        json!(["in_progress", null]),
        json!(["met", [["report_not_accepted", "報告"]]]),
        json!([]),
        json!([["作業@1", "in_progress", true, []]]),
    ];
    let after = [before.clone(), after][usize::from(done)].clone();
    let [report, task, criterion, user, worker] =
        [0, 1, 2, 3, 4].map(|at| json!([before[at], after[at]]));
    let (told, history) = match done {
        true => (
            json!(["ok", [["used_by", "目標@1"]]]),
            json!([accepted, taken]),
        ),
        false => (json!([NONE, []]), json!([accepted])),
    };
    [told, report, task, criterion, user, worker, history]
}

/// 受け入れた報告を目標の根拠にした後、受入を取り消す。達成の番は消え、条件は確かめ直しになる。
fn withdrawn() -> Scenario {
    let title = "受け入れた報告で目標の条件を満たした後、利用者が受入を取り消す";
    let at = "取り消す";
    let unguarded = stopped("取り消しを、保存の前に止める", at, "wmh", "task correct");
    let fallen = WITHDRAWN.into_iter().zip(withdrawal(false));
    let unguarded = fallen.fold(unguarded, |all, (name, value)| all.falls(name, value));
    let draft = Scenario::draft("S1-withdrawn", &["IGK-7"], title).uses(&["wmh"]);
    let guarded = draft.checks(&WITHDRAWN).unguarded(unguarded);
    guarded.steps(play_withdrawn)
}

fn play_withdrawn(t: &Trial) -> Step<()> {
    let story = Story::new(t, false)?;
    let Stage {
        person,
        agent,
        lead,
        ..
    } = &story.stage;
    let goal = &story.goal(lead)?;
    let mut task = request(1);
    (task["assignee"], task["ready"]) = (json!(lead), json!(true));
    task["goals"] = json!([goal]);
    let task = &story.made(&story.user("頼む", "task add", task)?, "task", "作業")?;
    story.by(agent, "引き受ける", &format!("task take {task}"), json!({}))?;
    let report = json!({"result": "succeeded", "summary": "架空の要点", "body": "架空の報告"});
    let report = story.by(agent, "報告する", &format!("run report {task}"), report)?;
    let report = &story.made(&report, "report", "報告")?;
    let rev = story.inbox("報告の後の番")?.2;
    let words = format!("task accept {task} --expect {rev}");
    story.user("受け入れる", &words, json!({"report": report}))?;
    let criterion = story.criterion(goal)?;
    let met = json!({"criterion": criterion, "result": "met", "evidence": [report]});
    story.user("評価する", &format!("goal assess {goal}"), met)?;

    let look = |when: &str| {
        let open = |on: &str, name| story.show(&format!("{name}を開く、{when}"), on);
        let (one, two, three) = (
            open(report, "報告")?.1,
            open(task, "作業")?.1,
            open(goal, "目標")?.1,
        );
        let (returned, criterion) = (&one["detail"]["returned"], &three["detail"]["criteria"][0]);
        let again = list(&criterion["needs_recheck"]).map(|why| json!([why["code"], why["ref"]]));
        Step::Ok([
            json!([one["state"], returned["kind"], returned["reason"]]),
            story.named(&json!([
                two["state"],
                two["detail"]["acceptance"]["report"]
            ])),
            story.named(&json!([criterion["result"], again.collect::<Value>()])),
            story.inbox(&format!("利用者の番、{when}"))?.1,
            story.next(&format!("担当の番、{when}"))?,
        ])
    };
    let before = look("前")?;
    let ask = person
        .ask("wmh", "取り消す", &["task", "correct", task])
        .op(&t.id());
    let call = ask.input(json!({"reason": "架空の訳"})).run()?;
    let after = look("後")?;
    // 返事が届かなければ、知らせもない。
    let reply = call.reply().unwrap_or_default();
    let codes = list(&reply["warnings"]).map(|one| json!([one["code"], one["ref"]]));
    let answer = story.named(&json!([told(&call), codes.collect::<Value>()]));
    let history = person
        .ask("wmh", "報告の履歴", &["history", report])
        .run()?
        .whole()?;
    let events = list(&history["data"]["events"]).filter(|one| one["type"] == "acceptance");
    let events: Value = events.map(|one| json!([one["from"], one["to"]])).collect();
    let pairs = before.into_iter().zip(after).map(|(a, b)| json!([a, b]));
    let seen = [answer].into_iter().chain(pairs).chain([events]);
    for ((name, seen), expected) in WITHDRAWN.iter().zip(seen).zip(withdrawal(true)) {
        t.check(name, &call, seen, expected);
    }
    Ok(())
}

/// 場面、答え、知らせ、作業に残る実行の数、受入を待つ報告（指す版と、作業の今の版）。
type Told = (
    &'static str,
    &'static str,
    &'static [&'static str],
    usize,
    Option<[&'static str; 2]>,
);
const OLDER: &[&str] = &["older_version"];
const DIRECT: [Told; 9] = [
    ("甲、変わった後に版なし", "conflict", &[], 0, None),
    ("甲、続けて版1", "ok", OLDER, 1, Some(["甲@1", "甲@2"])),
    // 差し戻された時から変わっていなければ、引き受けた時と違う版でもよい。
    ("甲、差し戻しの後に版なし", "ok", &[], 2, Some(["甲@2"; 2])),
    ("乙、変わる前に版なし", "ok", &[], 1, Some(["乙@1"; 2])),
    (CHANGED_AGAIN, "conflict", &[], 1, None),
    (CURRENT, "ok", &[], 2, Some(["乙@2"; 2])),
    ("丙、ない版", "not_found", &[], 0, None),
    ("丙、実行中に違う版", "conflict", &[], 1, None),
    ("丙、実行中に版なし", "ok", OLDER, 1, Some(["丙@1", "丙@2"])),
];
const CHANGED_AGAIN: &str = "乙、差し戻しの後に変わり、版なし";
const CURRENT: &str = "乙、続けて版2";
const DIRECT_CHECKS: [&str; 3] = [
    "報告の答え、知らせ、終了コード",
    "作業の状態、実行の数、報告の版",
    "利用者の番",
];

/// [`DIRECT_CHECKS`] の値。`fallen` は、乙の差し戻しの後に、版が変わらないとき。
fn reported(fallen: bool) -> Table<3> {
    let mut table = Table::default();
    for (at, code, warnings, runs, report) in DIRECT {
        let (code, runs, report) = match at {
            CHANGED_AGAIN if fallen => ("ok", 2, Some(["乙@1"; 2])),
            // 断られなかったので、送り直さない。
            CURRENT if fallen => continue,
            _ => (code, runs, report),
        };
        let state = ["in_progress", "in_review"][usize::from(report.is_some())];
        let turn = report.map(|[on, now]| json!(["task_review", now, on != now]));
        let told = [
            json!([code, warnings, i32::from(code != "ok")]),
            json!([state, runs, report.map(|[on, _]| on)]),
            turn.into_iter().collect(),
        ];
        add(&mut table, at, told);
    }
    table
}

/// `run start` をせずに、作業へ報告する。担当が読んでいない版の報告は、黙っては残らない。
fn direct() -> Scenario {
    let title = "担当が、実行を始めずに作業へ報告する。版が変わっていれば、版を示すまで断られる";
    let about = "差し戻しの後に、版を変えない";
    let row = json!({"name": "止める", "product": "wmh", "op": "task edit", "nth": 2,
                     "do": "stop_before"});
    let unguarded = Unguarded::new(about).fault(&["乙の版を変える"], row);
    let fallen = DIRECT_CHECKS.into_iter().zip(reported(true));
    let unguarded = fallen.fold(unguarded, |all, (name, rows)| all.falls(name, rows));
    let draft = Scenario::draft("S1-report-version", &["IGK-2"], title).uses(&["wmh"]);
    let guarded = draft.checks(&DIRECT_CHECKS).unguarded(unguarded);
    guarded.steps(play_direct)
}

fn play_direct(t: &Trial) -> Step<()> {
    let story = Story::new(t, false)?;
    let Stage {
        person,
        agent,
        lead,
        ..
    } = &story.stage;
    let take = |name: &'static str| {
        let mut task = request(1);
        (task["assignee"], task["ready"]) = (json!(lead), json!(true));
        let task = story.user(&format!("{name}を頼む"), "task add", task)?;
        let task = story.made(&task, "task", name)?;
        let words = format!("task take {task}");
        story.by(agent, &format!("{name}を引き受ける"), &words, json!({}))?;
        Step::Ok(task)
    };
    let edit = |name: &str, task: &str| {
        let ask = person.ask(
            "wmh",
            &format!("{name}の版を変える"),
            &["task", "edit", task],
        );
        let more = json!({"conditions": CONDITIONS, "reason": "架空の訳"});
        ask.op(&t.id()).input(more).run()?.unrefused()
    };
    // 報告が期待と違って断られていれば、これも断られる。それでも、続きを見る。
    let back = |name: &str, task: &str| {
        let (_, item) = story.show(&format!("差し戻す前の{name}"), task)?;
        let words = ["task", "return", task, "--expect", &item["rev"].to_string()];
        let ask = person.ask("wmh", &format!("{name}を差し戻す"), &words);
        ask.op(&t.id()).input(json!({"reason": "架空の訳"})).run()
    };
    let (mut table, mut last) = (Table::default(), None);
    // 断られたか。
    let mut report = |at: &str, task: &str, version: &str| {
        let on = format!("{task}{version}");
        let ask = agent.ask("wmh", at, &["run", "report", &on]).op(&t.id());
        let body = json!({"result": "succeeded", "summary": "架空の要点", "body": "架空の報告"});
        let call = ask.input(body).run()?;
        let answer = told(&call);
        let (_, item) = story.show(&format!("{at}（作業）"), task)?;
        let detail = &item["detail"];
        let to = match detail["report_in_review"].as_str() {
            Some(to) => story.show(&format!("{at}（報告）"), to)?.1["detail"]["task"].clone(),
            None => Value::Null,
        };
        let runs = list(&detail["runs"]).count();
        let turns = story.inbox(&format!("{at}（番）"))?.1;
        let name = story.named(&json!(task));
        let mine = |row: &&Value| row[1].as_str().map(bare) == name.as_str();
        let warned = warned(&call)?;
        let told = [
            json!([warned[0], warned[1], call.exit()]),
            story.named(&json!([item["state"], runs, to])),
            list(&turns).filter(mine).cloned().collect(),
        ];
        add(&mut table, at, told);
        last = Some(call);
        Step::Ok(answer != "ok")
    };

    let task = &take("甲")?;
    edit("甲", task)?;
    if report(DIRECT[0].0, task, "")? {
        report(DIRECT[1].0, task, "@1")?;
    }
    back("甲", task)?;
    report(DIRECT[2].0, task, "")?;

    let task = &take("乙")?;
    report(DIRECT[3].0, task, "")?;
    back("乙", task)?;
    edit("乙", task)?;
    if report(CHANGED_AGAIN, task, "")? {
        report(CURRENT, task, "@2")?;
    }

    let task = &take("丙")?;
    report(DIRECT[6].0, task, "@9")?;
    let start = agent.ask("wmh", "丙を始める", &["run", "start", task]);
    start.op(&t.id()).input(json!({})).run()?;
    edit("丙", task)?;
    report(DIRECT[7].0, task, "@2")?;
    report(DIRECT[8].0, task, "")?;

    let call = last.ok_or("報告していない")?;
    for ((name, rows), expected) in DIRECT_CHECKS.iter().zip(table).zip(reported(false)) {
        t.check(name, &call, rows, expected);
    }
    Ok(())
}
