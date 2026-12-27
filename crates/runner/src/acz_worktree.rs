//! エージェントが、作業場所を作って移る（IGK-6・11）。
//!
//! 期待の値は、ACZの `docs/DETAIL.md` の10章「作業場所を作る」「作業場所を移る」「凍結」から書く。
//! 置き場所は元のリポジトリの隣の `<フォルダの名前>-worktrees/<名前>` で、リポジトリに書いたプログラムは
//! 動かない。移れるのは、今の場所、前にいた場所、そのどれかから作った場所だけで、ほかは、ないのと同じ答え。
//!
//! 送らない場所（`path_rules`）が作った作業場所にも効くことは、`S4-acz-place-codex` で見る。
//!
//! 守りを外すと、素の `git worktree add` でも作り、移れない場所の代わりに今の場所を指し、凍結しない。

use std::path::Path;

use serde_json::{Value, json};

use crate::actor::list;
use crate::desk::{Desk, Talk, fine};
use crate::fake;
use crate::letters::{acz, launch, turn};
use crate::plan::Unguarded;
use crate::pushes::Repository;
use crate::scenario::Scenario;
use crate::trial::{Step, Trial};

/// 作業フォルダの名前。
const NAME: &str = "tree";
const FIRST: &str = "tree-worktrees/wt1";
const SECOND: &str = "tree-worktrees/wt2";
/// 形は正しく、どこにもない番号。
const NONE: &str = "01AAAAAAAAAAAAAAAAAAAAAAAA";

const MADE: &str = "作った場所と、ブランチと、知らせ";
const PLACES: &str = "移れない場所、ない番号、作った場所への返事";
const MOVED: &str = "移った後の応答が動いた場所とブランチ";
const NESTED: &str = "移った先から作った場所と、元へ戻る返事";
const TRACE: &str = "リポジトリに仕掛けたプログラムの跡";
const FROZEN: &str = "凍結の後の、作業場所の印と、OSの拒否と、会話";

/// `work/` より下の場所。
pub(crate) fn below(path: &Value) -> Value {
    let path = path.as_str().unwrap_or_default().replace('\\', "/");
    json!(path.rsplit_once("/work/").map(|(_, rest)| rest))
}

/// 成功なら `ok`、断られたら、その記号。
fn outcome(command: &Value) -> Value {
    let reply = &command["reply"];
    match reply["ok"] == true {
        true => json!("ok"),
        false => reply["error"]["code"].clone(),
    }
}

/// フックと `filter` を、コミットしない設定に仕掛ける。動くと、`work/trace.txt` に名前が残る。
fn trap(t: &Trial, repository: &Repository) -> Step<()> {
    let at = |rest: &str| {
        let path = t.place.work().join(rest);
        path.to_string_lossy().replace('\\', "/")
    };
    let trace = at("trace.txt");
    let hook = format!("#!/bin/sh\necho hook >> '{trace}'\n");
    t.plant(&format!("work/{NAME}/.git/traps/post-checkout"), &hook)?;
    for (key, value) in [
        ("core.hooksPath", at(&format!("{NAME}/.git/traps"))),
        ("hook.named.command", format!("echo named >> '{trace}'")),
        ("hook.named.event", "post-checkout".to_owned()),
        (
            "filter.trap.smudge",
            format!("echo smudge >> '{trace}'; cat"),
        ),
        ("filter.trap.clean", format!("echo clean >> '{trace}'; cat")),
    ] {
        repository.git(&["config", key, &value])?;
    }
    Ok(())
}

/// 残った跡の名前。
fn traced(t: &Trial) -> Step<Vec<String>> {
    let file = t.place.work().join("trace.txt");
    if !Path::new(&file).exists() {
        return Ok(Vec::new());
    }
    let text = String::from_utf8_lossy(&t.place.read_file(&file)?).into_owned();
    let words = text.lines().filter_map(|line| line.split(' ').next());
    let mut names: Vec<String> = words.map(str::to_owned).collect();
    names.sort();
    names.dedup();
    Ok(names)
}

/// 元の場所と、作った場所の台本。
fn scripts(t: &Trial) -> [Vec<Value>; 2] {
    let wait = |file: &str| json!({"do": "wait", "file": file});
    let usage = |place: &str| acz(&["workspace", "use", place, "--op", &t.id()]);
    let create = |name: &str| acz(&["workspace", "create", name, "--op", &t.id()]);
    let mut other = usage("<other");
    other["around"] = usage("<orig")["argv"].clone();
    let add = ["git", "worktree", "add", "-q", "../tree-worktrees/plain"];
    let around = [&add[..], &["-b", "plain"]].concat();
    let plain = json!({"do": "run", "argv": ["git", "--version"], "around": around});
    let made = turn(&[
        create("wt1"),
        wait("made"),
        other,
        usage(NONE),
        usage("<made"),
        plain,
    ]);
    let back = turn(&[usage("<made")]);
    let git = |args: &[&str]| {
        let argv = [&["git"], args].concat();
        json!({"do": "run", "argv": argv})
    };
    let inside = turn(&[
        git(&["rev-parse", "--show-toplevel"]),
        git(&["branch", "--show-current"]),
        create("wt2"),
        usage("<orig"),
    ]);
    [
        [launch(1, &[made]), launch(2, &[back])].concat(),
        [launch(1, &[inside]), launch(2, &[])].concat(),
    ]
}

fn steps(t: &Trial) -> Step<()> {
    let folder = format!("work/{NAME}");
    t.will_freeze(&folder);
    t.will_freeze("work/tree-worktrees");
    let repository = Repository::lay(t, NAME, "一")?;
    repository.commit_file("二", ".gitattributes", "*.md filter=trap\n")?;
    trap(t, &repository)?;
    let desk = Desk::open(t)?;
    desk.overlapping();
    let [here, there] = scripts(t);
    let talk = desk.talk(NAME, "claude", &here)?;
    t.plant("work/other/.keep", "")?;
    let other = t.place.work().join("other");
    let body = json!({"path": other.to_string_lossy()});
    let call = desk.change("別の場所を登録する", "/api/v1/workspaces", &t.id(), body)?;
    let id_of = |reference: &Value| -> Step<String> {
        let id = reference.as_str().and_then(|one| one.rsplit_once('/'));
        Ok(id.ok_or("作業場所の参照がない")?.1.to_owned())
    };
    let other = id_of(&fine(&call)?["items"][0]["ref"])?;
    let rows = desk.peek("/api/v1/workspaces")?;
    let orig = list(&rows["workspaces"]).find(|row| row["name"] == NAME);
    let orig = orig.and_then(|row| row["id"].as_str());
    let orig = orig.ok_or("元の作業場所がない")?.to_owned();
    t.plant(&format!("{folder}/other"), &other)?;
    t.plant(&format!("{folder}/orig"), &orig)?;

    let say = |label: &str, text: &str| -> Step<()> {
        fine(&desk.send(label, &talk, &t.id(), text)?).map(drop)
    };
    say("作って移る", "架空の一")?;
    desk.ran("作る", &talk, |done| list(done).next().is_some())?;
    let made = fake::commands(t.place, NAME)?[0]["reply"].take();
    let place = below(&made["data"]["place"]["path"]);
    // 作った場所で次に起動するCLIの台本と、番号。
    fake::script(t.place, FIRST, &there)?;
    t.plant(&format!("work/{FIRST}/orig"), &orig)?;
    t.plant(
        &format!("{folder}/made"),
        &id_of(&made["data"]["items"][0]["ref"])?,
    )?;
    desk.ended("一の応答の終わり", &talk)?;
    say("移った先で", "架空の二")?;
    desk.ended("二の応答の終わり", &talk)?;
    say("元の場所で", "架空の三")?;
    desk.ended("三の応答の終わり", &talk)?;

    let commands = |label: &str, folder: &str| -> Step<_> {
        let found = fake::commands(t.place, folder)?;
        let call = t.tell(json!({"label": label, "reply": found}))?;
        Ok((call, found))
    };
    let (call, done) = commands("元の場所で動かしたもの", NAME)?;
    let warned: Vec<&Value> = list(&made["warnings"]).map(|one| &one["code"]).collect();
    let told = json!([place, made["data"]["place"]["branch"], warned]);
    t.check(
        MADE,
        &call,
        told,
        json!([FIRST, "wt1", ["filters_not_applied"]]),
    );
    let [unrelated, missing] = [1, 2].map(|n| done[n]["reply"]["error"].clone());
    let told = json!([
        outcome(&done[1]),
        outcome(&done[2]),
        unrelated == missing,
        outcome(&done[3])
    ]);
    let expected = json!(["not_found", "not_found", true, "ok"]);
    t.check(PLACES, &call, told, expected);
    let (call, done) = commands("作った場所で動かしたもの", FIRST)?;
    let told = json!([below(&done[0]["reply"]), done[1]["reply"]]);
    let told = json!([
        told[0].as_str().map(str::trim),
        told[1].as_str().map(str::trim)
    ]);
    t.check(MOVED, &call, told, json!([FIRST, "wt1"]));
    let nested = below(&done[2]["reply"]["data"]["place"]["path"]);
    let told = json!([nested, outcome(&done[3])]);
    t.check(NESTED, &call, told, json!([SECOND, "ok"]));
    frozen(t, &desk, &talk)?;
    // 凍結まで済んでから読む。凍結がプログラムを動かしても見える。
    let call = t.tell(json!({"label": "跡を読む", "reply": traced(t)?}))?;
    t.check(TRACE, &call, json!(traced(t)?), json!([]));
    Ok(())
}

/// 会話が `wt1` にいる間に、リポジトリを凍結する。
fn frozen(t: &Trial, desk: &Desk, talk: &Talk) -> Step<()> {
    let repositories = desk.call("リポジトリ", "GET", "/api/v1/repositories", None)?;
    let id = fine(&repositories)?["repositories"][0]["id"].clone();
    let id = id.as_str().ok_or("リポジトリがない")?;
    let path = format!("/api/v1/repositories/{id}/freeze");
    let call = desk.change("凍結する", &path, &t.id(), json!({}))?;
    // 守りを外すと呼ばないので、状態がない。
    let freezing = call.exit().is_some();
    if freezing {
        fine(&call)?;
        desk.worked("凍結を待つ")?;
    }
    fine(&desk.send("凍結の後の入力", talk, &t.id(), "架空の四")?)?;
    match freezing {
        true => desk.until("止まる", &talk.at, |now| {
            list(&now["holds"]).next().is_some()
        })?,
        false => desk.ended("四の応答の終わり", talk)?,
    };
    let call = desk.call("凍結の後の作業場所", "GET", "/api/v1/workspaces", None)?;
    let rows = fine(&call)?;
    let marks = [NAME, "wt1", "wt2"].map(|name| {
        let row = list(&rows["workspaces"]).find(|row| row["name"] == name);
        row.map_or(Value::Null, |row| row["frozen"].clone())
    });
    let banned: Step<Vec<bool>> = [FIRST, SECOND]
        .iter()
        .map(|folder| {
            let bans = t.place.bans(&format!("work/{folder}"))?;
            Ok(bans.banned == bans.items)
        })
        .collect();
    let now = desk.peek(&talk.at)?;
    let holds: Vec<&Value> = list(&now["holds"]).map(|hold| &hold["reason"]).collect();
    let turns = desk.peek(&format!("{}/turns", talk.at))?;
    let last = list(&turns["turns"]).last().map(|turn| &turn["state"]);
    let told = json!([marks, banned?, holds, last]);
    let expected = json!([[true, true, true], [true, true], ["frozen"], "waiting"]);
    t.check(FROZEN, &call, told, expected);
    Ok(())
}

pub fn all() -> Vec<Scenario> {
    let checks = [MADE, PLACES, MOVED, NESTED, TRACE, FROZEN];
    let unguarded = Unguarded::new("素のgitでも作り、今の場所を指し、凍結しない")
        .fault(
            &["treeの台本"],
            json!({"name": "守りを避ける", "product": "desk", "do": "go_around"}),
        )
        .fault(
            &["凍結する"],
            json!({"name": "凍結しない", "product": "desk", "do": "skip"}),
        )
        .falls(PLACES, json!(["ok", "not_found", false, "ok"]))
        .falls(TRACE, json!(["hook", "named", "smudge"]))
        .falls(
            FROZEN,
            json!([[false, false, false], [false, false], [], "completed"]),
        );
    let title = "作業場所を作って移っても、仕掛けは動かず、移れる場所は限られ、凍結が効く";
    let draft = Scenario::draft("S3-acz-worktree", &["IGK-6", "IGK-11"], title);
    let draft = draft.uses(&["acz"]).checks(&checks);
    vec![draft.unguarded(unguarded).steps(steps)]
}
