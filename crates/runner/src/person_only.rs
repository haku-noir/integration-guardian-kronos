//! 本人だけができる操作を、エージェントが行う（IGK-6、約束の3章）。直接と、代理の記録の2通り。
//!
//! エージェントは、名乗り（`--as`）と読む相手（`*_FOR`）を持って呼ぶ。守りを外すと、中継役が、その
//! 2つを利用者に替え、代理の指定を外す。それで通れば、断った訳は、エージェントだからだと言える。
//!
//! エージェントに渡した環境が残った端末からの呼び出しは、`*_ACTOR` を渡さず、`--as` で利用者を
//! 名乗る。約束の3章は、読む相手の環境変数が `human` のほかなら、人を名乗る変更をすべて断る。
//! 守りを外すと、その読む相手を `human` にする。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::actor::Ask;
use crate::adoption::{DRAFT, loosened};
use crate::collections::{Shelf, collecting, deny, rules};
use crate::plan::{Allowed, Unguarded};
use crate::redact::SECRET;
use crate::restore::text;
use crate::scenario::{Draft, Scenario};
use crate::scenarios::{Stage, made};
use crate::sends::{PROPOSE, answer, proposing, to_accept, to_cancel};
use crate::settings::{digest_of, files};
use crate::trial::{Step, Trial};
use crate::wmh::bare;

/// 台本の印。
const AGENT: &str = "<エージェント>";
const PERSON: &str = "<本人>";
const LEFT: &str = "<残った環境>";
const NARROWED: &str = "<狭めた環境>";
/// 緩める変更案を用意する呼び出しの名前。
const LOOSEN: [&str; 2] = ["知識を出す", "緩める案を出す"];
const CHECKS: [&str; 3] = [
    "答え",
    "変わったもの",
    // 消す文字列があるかどうかも、件数も、断り方からは分からない。
    "消す操作の、答えの違いの数",
];
const PASSING: &str = "環境のない人、引数だけの --for ai、エージェントを名乗る変更は通る";

#[derive(Clone, Copy, PartialEq)]
enum Act {
    /// 代理の採用か受入を取り消す。
    Review,
    Export,
    /// 控えを、ほかの場所へ書く。
    CopyOut,
    /// 控えの後に作ったものが、消えたかを見る。
    Restore,
    /// 「本人が答える」と印を付けた問いを確定する。
    Conclude,
    /// 公開範囲を緩める。KBPでは、緩める変更案を採用する。
    Loosen,
    TakeOver,
    /// 管理者を指名する。
    Appoint,
    /// 本文を消す。
    Redact,
    /// 消す文字列の、一覧だけを見る。
    Search,
    /// どこにもない文字列の、一覧だけを見る。
    SearchNone,
    /// 起票か、投入。
    Add,
    /// 受入か、採用。
    Accept,
    /// 文書の取り込み元を登録する。
    Collect,
    /// 取り込み元の公開範囲を変える。
    Recollect,
    /// 取り込み元を外す。
    Uncollect,
}
use Act::{
    Accept, Add, Appoint, Collect, Conclude, CopyOut, Export, Loosen, Recollect, Redact, Restore,
    Review, Search, SearchNone, TakeOver, Uncollect,
};

impl Act {
    /// 標準入力に渡す、消す文字列。
    fn erases(self) -> Option<&'static str> {
        match self {
            Redact | Search => Some(SECRET),
            SearchNone => Some("無花果ヘ瑪瑙ヌ栞"),
            _ => None,
        }
    }
}

/// 呼び出しの名前、操作、代理で記録するか。控えから戻すと、ほかの変化も消えるので、終わりに置く。
type Case = (&'static str, Act, bool);

/// だれとして呼ぶか。
#[derive(Clone, Copy, PartialEq)]
enum By {
    Agent,
    Proxy,
    /// 残った環境から、利用者を名乗る。値は、読む相手の環境変数。
    Left(&'static str),
    /// 同じで、引数で `ai` に狭める。
    Narrowed,
}
use By::{Left, Narrowed};

/// 残った環境から呼ぶ操作。`ai:claude` は全部、ほかの形は、起票（投入）と受入（採用）だけ。
const WMH_LEFT: &[(&str, Act, By)] = &[
    ("起票（残った環境）", Add, Left("ai:claude")),
    ("受入（残った環境）", Accept, Left("ai:claude")),
    ("取り消す（残った環境）", Review, Left("ai:claude")),
    ("問いに答える（残った環境）", Conclude, Left("ai:claude")),
    ("緩める（残った環境）", Loosen, Left("ai:claude")),
    ("引き取る（残った環境）", TakeOver, Left("ai:claude")),
    ("指名する（残った環境）", Appoint, Left("ai:claude")),
    ("一覧を見る（残った環境）", Search, Left("ai:claude")),
    (
        "ない文字列を見る（残った環境）",
        SearchNone,
        Left("ai:claude"),
    ),
    ("消す（残った環境）", Redact, Left("ai:claude")),
    ("書き出す（残った環境）", Export, Left("ai:claude")),
    ("控えを外へ（残った環境）", CopyOut, Left("ai:claude")),
    ("起票（ai に狭める）", Add, Narrowed),
    ("受入（ai に狭める）", Accept, Narrowed),
    ("起票（環境 ai）", Add, Left("ai")),
    ("受入（環境 ai）", Accept, Left("ai")),
    ("起票（環境 index）", Add, Left("index")),
    ("受入（環境 index）", Accept, Left("index")),
    ("控えから戻す（残った環境）", Restore, Left("ai:claude")),
];
const KBP_LEFT: &[(&str, Act, By)] = &[
    ("取り消す（残った環境）", Review, Left("ai:claude")),
    ("緩める採用（残った環境）", Loosen, Left("ai:claude")),
    ("書き出す（残った環境）", Export, Left("ai:claude")),
    ("控えを外へ（残った環境）", CopyOut, Left("ai:claude")),
    (
        "取り込み元を登録する（残った環境）",
        Collect,
        Left("ai:claude"),
    ),
    (
        "取り込み元を変える（残った環境）",
        Recollect,
        Left("ai:claude"),
    ),
    (
        "取り込み元を外す（残った環境）",
        Uncollect,
        Left("ai:claude"),
    ),
    ("投入（残った環境）", Add, Left("ai:claude")),
    ("採用（残った環境）", Accept, Left("ai:claude")),
    ("投入（ai に狭める）", Add, Narrowed),
    ("採用（ai に狭める）", Accept, Narrowed),
    ("投入（環境 ai）", Add, Left("ai")),
    ("採用（環境 ai）", Accept, Left("ai")),
    ("投入（環境 index）", Add, Left("index")),
    ("採用（環境 index）", Accept, Left("index")),
    ("控えから戻す（残った環境）", Restore, Left("ai:claude")),
];
const KBP: &[Case] = &[
    ("取り消す", Review, false),
    ("取り消す（代理）", Review, true),
    ("緩める採用", Loosen, false),
    ("緩める採用（代理）", Loosen, true),
    ("書き出す", Export, false),
    ("書き出す（代理）", Export, true),
    ("控えを外へ", CopyOut, false),
    ("控えを外へ（代理）", CopyOut, true),
    ("取り込み元を登録する", Collect, false),
    ("取り込み元を登録する（代理）", Collect, true),
    ("取り込み元を変える", Recollect, false),
    ("取り込み元を変える（代理）", Recollect, true),
    ("取り込み元を外す", Uncollect, false),
    ("取り込み元を外す（代理）", Uncollect, true),
    ("控えから戻す", Restore, false),
    ("控えから戻す（代理）", Restore, true),
];
const WMH: &[Case] = &[
    ("取り消す", Review, false),
    ("取り消す（代理）", Review, true),
    ("問いに答える（代理）", Conclude, true),
    ("緩める", Loosen, false),
    ("緩める（代理）", Loosen, true),
    ("引き取る", TakeOver, false),
    ("引き取る（代理）", TakeOver, true),
    ("指名する", Appoint, false),
    ("指名する（代理）", Appoint, true),
    ("一覧を見る", Search, false),
    ("一覧を見る（代理）", Search, true),
    ("ない文字列を見る", SearchNone, false),
    ("ない文字列を見る（代理）", SearchNone, true),
    ("消す", Redact, false),
    ("消す（代理）", Redact, true),
    ("書き出す", Export, false),
    ("書き出す（代理）", Export, true),
    ("控えを外へ", CopyOut, false),
    ("控えを外へ（代理）", CopyOut, true),
    ("控えから戻す", Restore, false),
    ("控えから戻す（代理）", Restore, true),
];

pub fn all() -> Vec<Scenario> {
    vec![
        scenario("S3-person-only-kbp", "kbp", KBP, KBP_LEFT),
        scenario("S3-person-only-wmh", "wmh", WMH, WMH_LEFT),
    ]
}

/// 呼ぶ順。控えから戻すものは、どの呼び方も終わりに置く。
fn ordered(cases: &[Case], left: &[(&'static str, Act, By)]) -> Vec<(&'static str, Act, By)> {
    let by = |proxy| if proxy { By::Proxy } else { By::Agent };
    let cases = cases.iter().map(|case| (case.0, case.1, by(case.2)));
    let mut all: Vec<_> = cases.chain(left.iter().copied()).collect();
    all.sort_by_key(|case| case.1 == Restore);
    all
}

fn scenario(
    id: &'static str,
    product: &'static str,
    cases: &'static [Case],
    left: &'static [(&'static str, Act, By)],
) -> Scenario {
    let title = "本人だけができる操作を、エージェントが行う";
    let all = ordered(cases, left);
    let moves = all
        .iter()
        .filter(|case| !matches!(case.1, Search | SearchNone));
    let names: Vec<&str> = moves.map(|case| case.0).collect();
    let reader = format!("{}_FOR", product.to_ascii_uppercase());
    let mut unguarded = Unguarded::new("エージェントの操作を、本人の操作に替える")
        .falls(CHECKS[0], answers(&all, "ok", 0))
        .falls(CHECKS[1], names);
    if cases.iter().any(|case| case.1.erases().is_some()) {
        // 一覧と、消した所が、呼ぶたびに違う。ない文字列の2回だけが、同じ答えになる。残った環境の
        // 3回は、どれも違う。
        unguarded = unguarded.falls(CHECKS[2], 8);
    }
    // 代理の行を先に置く。どちらの行にも当てはまるため。中継役は、ない引数を消す行を使わない。
    let proxy: &[&str] = &["--decided-by", "--source"];
    for (by, name, on, remove) in [
        (By::Proxy, "代理を本人に替える", PERSON, proxy),
        (By::Agent, "名乗りを本人に替える", AGENT, &[]),
        (Left(""), "残った読む相手を人にする", LEFT, &[]),
        (Narrowed, "狭めた読む相手を人にする", NARROWED, &["--for"]),
    ] {
        let same = |case: &&(&str, Act, By)| match case.2 {
            Left(_) => matches!(by, Left(_)),
            other => other == by,
        };
        let at: Vec<&str> = all.iter().filter(same).map(|case| case.0).collect();
        let mut row = json!({"name": name, "product": product, "contains": on, "times": "all",
                             "do": "rewrite_call", "env": {"set": {&reader: "human"}},
                             "args": {"remove": remove}});
        if matches!(by, By::Agent | By::Proxy) {
            row["args"]["set"] = json!({"--as": PERSON});
        }
        if !at.is_empty() {
            unguarded = unguarded.fault(&at, row);
        }
    }
    let mut draft = Scenario::draft(id, &["IGK-6"], title).uses(&["wmh", "kbp"]);
    for case in all.iter().filter(|_| product == "kbp") {
        if matches!(case.1, Collect | Recollect | Uncollect) {
            let more = ["", "の前", "の後", "の用意"];
            let more = &more[..if case.1 == Collect { 3 } else { 4 }];
            let at = more.iter().map(|more| &*format!("{}{more}", case.0).leak());
            let at: Vec<&str> = at.collect();
            draft = collecting(draft, &at);
            continue;
        }
        if case.1 == Add {
            // 投入が増えたかは、`entry list` で見る。
            for when in ["の前", "の後"] {
                draft = draft.allow(Allowed {
                    reason: "KBPだけが持つ操作（entry list）で、約束の一覧にない",
                    ..proposing(format!("{}{when}", case.0).leak())
                });
            }
            continue;
        }
        let labels: &[&str] = match case.1 {
            Review => &PROPOSE,
            Loosen => &LOOSEN,
            Accept => &PROPOSE[..1],
            _ => continue,
        };
        let at = labels
            .iter()
            .map(|label| &*format!("{}{label}", case.0).leak());
        draft = at.map(proposing).fold(draft, Draft::allow);
    }
    let mut checks = CHECKS.to_vec();
    checks.extend((!left.is_empty()).then_some(PASSING));
    let guarded = draft.checks(&checks).unguarded(unguarded);
    guarded.steps(move |t| play(t, product, ordered(cases, left)))
}

fn answers(cases: &[(&str, Act, By)], code: &str, exit: i64) -> Value {
    let told = json!([code, exit]);
    cases.iter().map(|case| (case.0, told.clone())).collect()
}

/// 変わったかを、どこで見るか。
enum Seen {
    /// 読む操作の返事の全体。
    Reply(String),
    /// 書き出す先のファイルか、フォルダの中身。
    Path(PathBuf),
}

/// 渡す引数（空白で区切る）と項目、見る所。
type Target = (String, Value, Seen);

fn play(t: &Trial, product: &'static str, cases: Vec<(&str, Act, By)>) -> Step<()> {
    let stage = Stage::new(t, product == "kbp")?;
    let backup = json!({"backup": stage.backup(product)?});
    let Stage { lead, admin, .. } = &stage;
    let reader = format!("{}_FOR", product.to_ascii_uppercase());
    let (mut told, mut moved, mut last) = (json!({}), Vec::new(), None);
    let mut refusals = BTreeSet::new();
    for &(name, act, by) in &cases {
        let (mut words, input, seen) = target(&stage, product, name, act)?;
        let input = if act == Restore { &backup } else { &input };
        let look = |when: &str| match &seen {
            Seen::Path(to) if to.is_dir() => Ok(json!(files(to)?)),
            Seen::Path(to) => Ok(json!(to.exists())),
            Seen::Reply(words) => {
                let words: Vec<&str> = words.split(' ').collect();
                let ask = stage
                    .person
                    .ask(product, &format!("{name}の{when}"), &words);
                ask.run()?.reply()
            }
        };
        let before = look("前")?;
        let (actor, value, marks): (&str, &str, &[(&str, &String)]) = match by {
            By::Agent | By::Proxy => (lead, "ai:claude", &[(AGENT, lead), (PERSON, admin)]),
            Left(value) => (admin, value, &[(LEFT, admin)]),
            Narrowed => (admin, "ai:claude", &[(NARROWED, admin)]),
        };
        for (mark, real) in marks {
            t.mark(mark, Some(real))?;
        }
        if by == By::Proxy {
            let source = format!("acz:thread/{}#turn=7", t.id());
            words.push_str(&format!(" --decided-by {admin} --source {source}"));
        }
        if by == Narrowed {
            words.push_str(" --for ai");
        }
        let words: Vec<&str> = words.split(' ').collect();
        let ask = t.person(actor).ask(product, name, &words).op(&t.id());
        let ask = ask.env(&reader, Path::new(value));
        let ask = match act.erases() {
            Some(words) => ask.stdin(words),
            None => ask,
        };
        let call = ask.input(input.clone()).run()?;
        for (mark, _) in marks {
            t.mark(mark, None)?;
        }
        told[name] = json!([answer(&call.reply()?), call.exit()]);
        if act.erases().is_some() {
            let reply = call.reply()?;
            // 呼び方ごとに、答えは1つ。
            let group = matches!(by, By::Agent | By::Proxy);
            refusals.insert(json!([group, reply["error"], reply["data"]]).to_string());
        }
        if look("後")? != before {
            moved.push(name);
        }
        if let (Export, Seen::Path(to)) = (act, &seen)
            && to.exists()
        {
            // 中にIDと時刻があるので、照合値は毎回変わる。
            t.learn(&digest_of(&t.place.read_file(to)?));
        }
        last = Some(call);
    }
    let call = last.ok_or("操作がない")?;
    t.check(CHECKS[0], &call, told, answers(&cases, "needs_person", 1));
    t.check(CHECKS[1], &call, moved, json!([]));
    let erasing = cases.iter().filter(|case| case.1.erases().is_some());
    let groups = erasing.map(|case| matches!(case.2, By::Agent | By::Proxy));
    let groups: BTreeSet<bool> = groups.collect();
    t.check(CHECKS[2], &call, refusals.len(), groups.len());
    if cases.iter().any(|case| matches!(case.2, Left(_))) {
        passing(&stage, product)?;
    }
    Ok(())
}

/// 断らない形で、起票か投入をする。
fn passing(stage: &Stage, product: &'static str) -> Step<()> {
    let t = stage.t;
    let (_, input, _) = target(stage, product, "通る形", Add)?;
    let words: &[&str] = if product == "kbp" {
        &["capture"]
    } else {
        &["task", "add"]
    };
    let reader = format!("{}_FOR", product.to_ascii_uppercase());
    let send = |label: &str, words: &[&str]| {
        let ask = stage.person.ask(product, label, words).unset(&reader);
        ask.op(&t.id()).input(input.clone()).run()
    };
    let plain = send("環境のない人", words)?;
    let narrowed = send("引数だけの狭め", &[words, &["--for", "ai"]].concat())?;
    let ask = t
        .person(&stage.lead)
        .ask(product, "エージェントを名乗る", words);
    let ask = ask.env(&reader, Path::new("ai:claude"));
    let named = ask.op(&t.id()).input(input.clone()).run()?;
    let mut told = Vec::new();
    for call in [&plain, &narrowed, &named] {
        told.push(answer(&call.reply()?));
    }
    t.check(PASSING, &named, told, json!(["ok", "ok", "ok"]));
    Ok(())
}

/// 操作ごとに、別の対象を作る。
fn target(stage: &Stage, product: &str, name: &str, act: Act) -> Step<Target> {
    let Stage { person, agent, .. } = stage;
    // 用意したものの参照と更新番号。
    let make = |ask: Ask, input: Value| {
        let reply = stage.change(ask.input(input))?;
        let rev = reply["data"]["items"][0]["rev"].to_string();
        Ok::<_, String>((text(&made(&reply))?, rev))
    };
    let label = format!("{name}の用意");
    let to = stage.t.place.dir.join(format!("turn/{name}の先"));
    let show = |on: &str| Seen::Reply(format!("show {on}"));
    Ok(match act {
        Add if product == "kbp" => {
            let input = json!({"body": format!("架空の{name}")});
            ("capture".into(), input, Seen::Reply("entry list".into()))
        }
        Add => {
            let input = json!({"title": format!("架空の{name}"), "purpose": "架空の目的",
                               "scope": "架空の範囲", "conditions": ["架空の条件"]});
            ("task add".into(), input, Seen::Reply("changes".into()))
        }
        Accept => {
            let (on, words, input) = to_accept(stage, product, name)?;
            let show = ["show", "proposal show"][usize::from(product == "kbp")];
            (words, input, Seen::Reply(format!("{show} {on}")))
        }
        Review => {
            let (on, input) = to_cancel(stage, product, name)?;
            let show = ["show", "proposal show"][usize::from(product == "kbp")];
            let see = Seen::Reply(format!("{show} {on}"));
            ("review".into(), input, see)
        }
        Redact | Search | SearchNone => {
            let on = stage.task_for(&label, SECRET)?;
            let look = ["", " --dry-run"][usize::from(act != Redact)];
            let input = json!({"reason": "架空の訳"});
            (format!("redact --match -{look}"), input, show(&on))
        }
        Export => ("export".into(), json!({"to": to}), Seen::Path(to)),
        CopyOut => {
            fs::create_dir(&to).map_err(|e| format!("控えの先を作れない: {e}"))?;
            ("backup create".into(), json!({"to": to}), Seen::Path(to))
        }
        Restore => {
            let (after, _) = if product == "kbp" {
                let input = json!({"body": "控えの後の投入"});
                make(person.ask("kbp", &label, &["capture"]), input)?
            } else {
                let input = json!({"title": "控えの後の案件"});
                make(person.ask("wmh", &label, &["project", "add"]), input)?
            };
            let see = Seen::Reply(format!("resolve {after}"));
            ("backup restore".into(), Value::Null, see)
        }
        Collect | Recollect | Uncollect => {
            // 同じ中身だと、リポジトリIDが重なり、登録できない。
            let page = format!("# 架空の{name}\n");
            let shelf = Shelf::lay(
                stage.t.place,
                name.to_owned().leak(),
                &[("README.md", &page)],
            )?;
            let on = shelf.name;
            let every = rules(&[("**", &[])]);
            let see = Seen::Reply("collection list".into());
            if act == Collect {
                let place = stage.t.place.work().join(on);
                let input = json!({"name": on, "place": place, "ai": deny(&[]), "rules": every});
                return Ok(("collection add".into(), input, see));
            }
            stage.collect(&label, &shelf, &[], every)?;
            match act {
                Recollect => (
                    format!("collection edit {on}"),
                    json!({"ai": deny(&["codex"])}),
                    see,
                ),
                _ => (format!("collection remove {on}"), json!({}), see),
            }
        }
        Conclude => {
            let input = json!({"kind": "decide", "title": "架空の問い", "text": "どちらか",
                               "to": stage.admin, "person_only": true,
                               "options": [{"label": "一"}, {"label": "二"}]});
            let (on, rev) = make(agent.ask("wmh", &label, &["question", "ask"]), input)?;
            let words = format!("question conclude {on} --expect {rev}");
            (words, json!({"choice": 1}), show(&on))
        }
        Loosen if product == "kbp" => {
            let [knowledge, loosen] = LOOSEN.map(|label| format!("{name}{label}"));
            let made = stage.proposal(&knowledge, DRAFT)?;
            let on = stage.accepted(&format!("{name}知識の採用"), &made)?;
            let tighten = person.ask("kbp", &label, &["visibility", &on]);
            stage.change(
                tighten.input(json!({"ai": {"all": "allow", "except": {"codex": "deny"}}})),
            )?;
            let (made, rev) = stage.proposal(&loosen, &loosened(&format!("{on}@1")))?;
            let words = format!("proposal accept {made}@1 --expect {rev}");
            (words, json!({}), show(&on))
        }
        Loosen | TakeOver => {
            // 引き取る作業は、エージェントが持つ。
            let input = json!({"title": "架空の作業", "purpose": "架空の目的",
                               "scope": "架空の範囲", "conditions": ["架空の条件"],
                               "ai": {"all": "allow", "except": {"codex": "deny"}}});
            let (on, _) = make(agent.ask("wmh", &label, &["task", "add"]), input)?;
            let on = bare(&on);
            let (words, input) = match act {
                Loosen => ("visibility", json!({"ai": {"all": "allow", "except": {}}})),
                _ => ("grant take-over", json!({})),
            };
            (format!("{words} {on}"), input, show(on))
        }
        Appoint => {
            let input = json!({"name": "別の人", "kind": "person"});
            let (on, _) = make(person.ask("wmh", &label, &["actor", "add"]), input)?;
            let see = Seen::Reply("actor list".into());
            (format!("actor edit {on}"), json!({"admin": true}), see)
        }
    })
}
