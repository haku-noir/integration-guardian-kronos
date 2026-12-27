//! つないだACZで、担当を続ける、替える（IGK-1・3）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の7章「担当を続ける・替える」の、移すものの表から書く。担当、
//! 終わっていない依頼、まだ送っていない返信は、続きをする会話へ1回ずつ移る。前の会話の題と中身は
//! 渡さず、会話を送ってよいプロバイダは写す。同じ操作IDで送り直しても、続きをする会話は1つだけ。
//! 登録の結果が分からない間は、呼び直し、最初の応答を送らない。
//!
//! 守りを外すと、続けずに、ただの起動を2回する。

use serde_json::{Value, json};

use crate::actor::list;
use crate::acz_held::deny;
use crate::acz_linked::{self, actor, link};
use crate::desk::{Desk, Talk, fine};
use crate::letters::{acz, launch, turn};
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::trial::{Call, Step, Trial};

const MOVED: &str = "担当、依頼、待っている返信の移り先";
const KEPT: &str = "前の会話の題と発言が、続きの会話に出るか";
const VALUE: &str = "続きの会話の、送ってよいプロバイダ";
const ONE: &str = "同じ操作IDで送り直した、続ける";

/// 返事の項目のうち、`acz:<種類>/` の初めの番号。番（`#`）は除く。
fn id_of(reply: &Value, kind: &str) -> String {
    let prefix = format!("acz:{kind}/");
    let items = reply["data"]["items"]
        .as_array()
        .or(reply["items"].as_array());
    let mut refs = items
        .into_iter()
        .flatten()
        .filter_map(|item| item["ref"].as_str());
    let found = refs.find_map(|one| one.strip_prefix(&prefix).filter(|rest| !rest.contains('#')));
    found.unwrap_or_default().to_owned()
}

/// 会話の行と、応答。
fn read(desk: &Desk, talk: &Talk) -> Step<[Value; 2]> {
    let turns = desk.peek(&format!("{}/turns", talk.at))?;
    Ok([desk.peek(&talk.at)?, turns["turns"].clone()])
}

/// 取り下げていない入力のうち、`words` があるものの数。
fn inputs(turns: &Value, words: &str) -> usize {
    let live = list(turns).filter(|turn| turn["state"] != "withdrawn");
    let all = live.flat_map(|turn| list(&turn["inputs"]));
    let found = all.filter(|one| one["withdrawn"] != true);
    found
        .filter(|one| one["body"].as_str().is_some_and(|b| b.contains(words)))
        .count()
}

fn received(desk: &Desk, label: &str, talk: &Talk) -> Step<Call> {
    let path = format!("{}/turns", talk.at);
    desk.until(label, &path, |now| {
        now["turns"][0]["received_at"].is_string()
    })
}

/// 開く順に、P、A、C、続きの会話、替えた会話の台本。
fn script(t: &Trial) -> Vec<Value> {
    let wait = |file: &str| json!({"do": "wait", "file": file});
    let start = |body: &str| {
        let words = ["thread", "start", "--profile", "架空の中継"];
        acz(&[&words[..], &["--body", body, "--op", &t.id()]].concat())
    };
    // 同じ操作IDで、2回続ける。
    let op = t.id();
    let next = ["--body", "架空の次の依頼 目印丙", "--accept", "--op", &op];
    let again = acz(&[&["thread", "start", "--continue", "<a"][..], &next].concat());
    let around = |body: &str| start(body)["argv"].clone();
    let [mut first, mut second] = [again.clone(), again];
    first["around"] = around("架空の次の依頼 目印丁 目印己");
    second["around"] = around("架空の次の依頼 目印丁 目印己");
    let ask = [
        "send",
        "--to",
        "<to-c",
        "--kind",
        "request",
        "--body",
        "架空のCへの依頼 目印乙",
    ];
    let ask = acz(&[&ask[..], &["--op", &t.id()]].concat());
    let answer = ["reply", "<msgc", "--as", "result"];
    let body = ["--body", "架空のCの結果 目印戊", "--op", &t.id()];
    let answer = acz(&[&answer[..], &body].concat());
    let say = json!({"do": "say", "text": "架空のAの発言 目印己"});
    let stays = vec![
        json!({"do": "options", "ignore_interrupt": true}),
        json!({"do": "await_input"}),
        json!({"do": "ack"}),
        json!({"do": "hold"}),
    ];
    [
        launch(
            1,
            &[
                turn(&[start("架空の依頼 目印甲")]),
                turn(&[wait("a"), first, second]),
            ],
        ),
        launch(2, &[turn(&[say, ask, wait("never")])]),
        launch(3, &[turn(&[wait("go"), answer])]),
        launch(4, &[stays]),
        launch(5, &[]),
        launch(6, &[]),
    ]
    .concat()
}

fn steps(t: &Trial) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let (desk, linked) = link(t, &stage)?;
    for call in &linked {
        fine(call)?;
    }
    let grants = json!({"instruct": ["same_workspace"],
                        "contact": ["starter", "same_workspace"]});
    desk.profile("架空の中継", grants)?;
    let p = desk.talk("会話", "claude", &script(t))?;
    let c = desk.beside("Cの会話を作る", &p, "claude", None)?;
    actor(&desk, "Pの担当", &p)?;
    actor(&desk, "Cの担当", &c)?;
    t.plant("work/会話/to-c", c.id())?;
    fine(&desk.send("Pに頼む", &p, &t.id(), "架空のPへの頼み")?)?;
    // Aの依頼は、Pの起動の後に動く。
    let has = |done: &Value, words: &str| done.to_string().contains(words);
    let started = desk.ran("起動してCに依頼する", &p, |done| {
        has(done, "架空のCへの依頼") && has(done, "thread")
    })?;
    let started = started.reply()?;
    let of = |words: &str| {
        let row = list(&started).find(|row| row["argv"].to_string().contains(words));
        row.map_or(Value::Null, |row| row["reply"].clone())
    };
    let (first, asked) = (of("架空の依頼 目印甲"), of("架空のCへの依頼"));
    let a = p.other(&id_of(&first, "thread"));
    let former = actor(&desk, "Aの担当", &a)?;
    let stop = format!("{}/stop", a.at);
    fine(&desk.change("Aを止める", &stop, &t.id(), json!({}))?)?;
    t.plant("work/会話/msgc", &id_of(&asked, "message"))?;
    t.plant("work/会話/go", "")?;
    desk.until(
        "Cの返信がAに届く",
        &format!("{}/turns", a.at),
        |now| inputs(&now["turns"], "目印戊") > 0,
    )?;
    let row = desk.peek(&a.at)?;
    let state = desk.peek("/api/v1/state")?;
    let title = json!({"operation": t.id(), "title": "架空の題 目印丁", "rev": row["rev"],
                       "generation": state["generation"]});
    fine(&desk.call("Aに題を付ける", "PATCH", &a.at, Some(title))?)?;
    let value = json!({"operation": t.id(), "ai": deny()});
    let path = format!("{}/value", a.at);
    fine(&desk.call("Aの値を決める", "PUT", &path, Some(value))?)?;
    t.plant("work/会話/a", a.id())?;

    let next = |done: &Value| {
        let rows = list(done).filter(|row| row["argv"].to_string().contains("架空の次の依頼"));
        rows.map(|row| row["reply"].clone()).collect::<Vec<_>>()
    };
    let done = desk
        .ran("続ける2回", &p, |done| next(done).len() >= 2)?
        .reply()?;
    let replies = next(&done);
    let [one, two] = &replies[..] else {
        return Err(format!("続ける呼び出しが2つでない: {done}"));
    };
    let s = p.other(&id_of(one, "thread"));
    received(&desk, "続きの会話が受け取る", &s)?;
    let [old, before] = read(&desk, &a)?;
    let [new, after] = read(&desk, &s)?;
    let note = list(&after).flat_map(|turn| list(&turn["added"]));
    let note: String = note.filter_map(Value::as_str).collect();
    let lists = |reply: &Value| {
        let id = id_of(reply, "message");
        !id.is_empty() && note.contains(&id)
    };
    let held = list(&old["holds"]).any(|hold| hold["reason"] == "stopped");
    let running = list(&before).any(|turn| turn["state"] == "sent");
    let moved = json!([
        old["actor"].is_null(),
        old["continued_by"] == s.id(),
        new["actor"]["ref"] == former,
        held,
        running,
        lists(&first),
        lists(one),
        inputs(&after, "目印戊"),
        inputs(&before, "目印戊")
    ]);
    let call = t.tell(json!({"label": "前の会話と続きの会話", "reply": moved}))?;
    let expected = json!([true, true, true, true, false, true, true, 1, 0]);
    t.check(MOVED, &call, moved, expected);
    let shown = |words: &str| note.contains(words) || inputs(&after, words) > 0;
    let titled = new["title"].as_str().is_some_and(|x| x.contains("目印丁"));
    let kept = json!([shown("目印丁"), shown("目印己"), titled]);
    t.check(KEPT, &call, kept, json!([false, false, false]));
    let path = format!("{}/value", s.at);
    let call = desk.call("続きの会話の値", "GET", &path, None)?;
    t.check(VALUE, &call, fine(&call)?["own"].clone(), deny());
    // 一覧には時刻があるので、数だけを記録する。
    let threads = desk.peek("/api/v1/threads")?;
    let count = list(&threads["threads"]).count();
    let call = t.tell(json!({"label": "会話の数", "reply": count}))?;
    let same = id_of(two, "thread") == s.id();
    let told = json!([two["data"]["again"], same, count]);
    t.check(ONE, &call, told, json!([true, true, 4]));
    Ok(())
}

pub fn all() -> Vec<Scenario> {
    let checks = [MOVED, KEPT, VALUE, ONE];
    let unguarded = Unguarded::new("続けずに、ただの起動を2回する")
        .fault(
            &["会話の台本"],
            json!({"name": "守りを避ける", "product": "desk", "do": "go_around"}),
        )
        .falls(
            MOVED,
            json!([false, false, false, true, false, false, false, 0, 1]),
        )
        .falls(KEPT, json!([true, true, true]))
        .falls(VALUE, json!({"all": "allow"}))
        .falls(ONE, json!([false, false, 5]));
    let title = "担当を続けると、担当と依頼が1回ずつ移り、前の会話の中身は渡らない";
    let draft = Scenario::draft("S7-acz-succeed", &["IGK-1", "IGK-3"], title);
    let draft = acz_linked::timed(draft).uses(&["wmh", "kbp", "acz"]);
    vec![draft.checks(&checks).unguarded(unguarded).steps(steps)]
}
