//! 仕事の始めから終わりまでの流れ（S1）。依頼の文と版、人と担当の番が、途中で崩れないか。
//!
//! **担当が `run start` をせずに、作業へ直接報告したときの版は、見ていない。** 引き受けた後に版が
//! 変わっていたら、どの版の報告になるかが、約束で決まっていない。

use std::cell::RefCell;

use serde_json::{Value, json};

use crate::actor::list;
use crate::plan::Unguarded;
use crate::restore::told;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::first;
use crate::trial::{Call, Step, Trial};
use crate::wmh::bare;

const CONDITIONS: [&str; 2] = ["架空の条件の一", "架空の条件の二"];

pub fn all() -> Vec<Scenario> {
    vec![changed()]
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
struct Story<'t> {
    stage: Stage<'t>,
    /// 毎回変わる参照と、その名前。
    names: RefCell<Vec<(String, &'static str)>>,
}

impl<'t> Story<'t> {
    fn new(t: &'t Trial) -> Step<Story<'t>> {
        let stage = Stage::new(t, false)?;
        let names = RefCell::new(vec![(stage.admin.clone(), "利用者")]);
        Ok(Story { stage, names })
    }

    /// 利用者の変更。`words` は、空白で区切る。
    fn user(&self, label: &str, words: &str, input: Value) -> Step<Value> {
        let words: Vec<&str> = words.split(' ').collect();
        self.stage
            .change(self.stage.person.ask("wmh", label, &words).input(input))
    }

    /// 担当の変更。
    fn worker(&self, label: &str, words: &str, input: Value) -> Step<Value> {
        let words: Vec<&str> = words.split(' ').collect();
        let ask = self.stage.agent.ask("wmh", label, &words);
        self.stage.change(ask.input(input))
    }

    /// 変更の返事にある、`kind` の種類の参照。後の値では `name` で示す。
    fn made(&self, reply: &Value, kind: &str, name: &'static str) -> Step<String> {
        let entry = first(reply, kind)?;
        self.names.borrow_mut().push((entry.clone(), name));
        Ok(entry)
    }

    /// 参照を名前に替えた値。知らない参照は、そのまま残る。
    fn named(&self, value: &Value) -> Value {
        let names = self.names.borrow();
        let text = value.to_string();
        let text = names
            .iter()
            .fold(text, |t, (entry, name)| t.replace(entry, name));
        text.parse().expect("名前に、JSONを壊す字はない")
    }

    /// 開いた作業の文を、[`asked`] と同じ形にする。
    fn words(&self, on: &Value, changed: &Value, [purpose, out, conditions]: [&Value; 3]) -> Value {
        let conditions: Vec<&Value> = list(conditions).map(|one| &one["text"]).collect();
        self.named(&json!([on, changed, purpose, out, conditions]))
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
    fn show(&self, label: &str, on: &str) -> Step<(Call, Value)> {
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
        let story = Story::new(t)?;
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
        story.worker("引き受ける", &format!("task take {task}"), json!({}))?;
        let run = story.worker("始める", &format!("run start {task}"), json!({}))?;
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
