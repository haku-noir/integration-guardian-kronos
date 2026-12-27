//! KBPの消去を送り直し、エージェントと違う件数では消せないことを見る（`S7-kbp-redact`）。
//!
//! 期待の値は、約束の3章と、KBPの `docs/detail.md` の「消去」「送り直し」「索引」から書く。呼び直しの
//! `outside` と `backups_erased` は今の様子なので、同じかは見ず、最初に示した場所が残ることを見る。
//!
//! 守りを外すと、送り直しの操作IDを新しくし、違う件数とエージェントの呼び出しを、正しい本人の
//! 呼び出しに替える。外し方が混ざらないように、送り直しは `S`、断りは `W` で見る。新しい操作IDでは
//! `--count` も外し、当たりが0件のときの件数の扱いに、値が左右されないようにする。

use serde_json::{Value, json};

use crate::actor::list;
use crate::kbp_redact::{S, W, writing, written};
use crate::plan::Unguarded;
use crate::restore::told;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::first;
use crate::trial::{Call, Step};

const PERSON: &str = "<本人>";
const CHECKS: [&str; 6] = [
    "届かなかった返事は、控えの中も消し、引用のない文書も示している",
    "送り直しは、同じ found と erased を返し、文字列を返事に出さない",
    "送り直しの outside に、最初の場所が全部ある",
    "消した変化は対象ごとに1件で、文字列はWMHのDBにだけ残る",
    "違う件数とエージェントは断られ、何も消さず、文字列も出ない",
    "控えから戻した後の呼び直しも、同じ結果で、最初の場所を返す",
];

/// `count` を渡して、`words` を消す。
fn send(stage: &Stage, label: &str, op: &str, count: &str, words: &str) -> Step<Call> {
    let ask = ["redact", "--match", "-", "--reason", "架空の訳", "--count"];
    let ask = stage
        .person
        .ask("kbp", label, &[&ask[..], &[count]].concat());
    ask.op(op).stdin(words).run()
}

/// 呼び直しても同じ項目。
fn result(reply: &Value) -> [Value; 2] {
    ["found", "erased"].map(|name| reply["data"][name].clone())
}

/// `outside` の場所。
fn places(reply: &Value) -> Vec<[Value; 2]> {
    let one = |one: &Value| [one["kind"].clone(), one["place"].clone()];
    list(&reply["data"]["outside"]).map(one).collect()
}

/// `outside` に、文書 `doc` が原本としてあるかと、`first` の場所のうち、ないものの数。
fn kept(reply: &Value, doc: &str, first: &[[Value; 2]]) -> (bool, usize) {
    let now = places(reply);
    let doc = format!("{doc}@");
    let here = now.iter().any(|[kind, place]| {
        kind == "original" && place.as_str().is_some_and(|at| at.starts_with(&doc))
    });
    (here, first.iter().filter(|one| !now.contains(one)).count())
}

pub fn scenario() -> Scenario {
    let title =
        "KBPの消去を呼び直しても二度消さず、残る場所を返し、エージェントと違う件数では消せない";
    let row = |name: &str, nth: u64, what: &str| json!({"name": name, "product": "kbp", "op": "redact", "nth": nth, "do": what});
    let rewrite = |name: &str, nth: u64, args: Value| {
        let mut row = row(name, nth, "rewrite_call");
        row["args"] = json!({ "set": args });
        row
    };
    let mut renewed = rewrite("操作IDを作り直す", 3, json!({"--op": "new"}));
    renewed["args"]["remove"] = json!(["--count"]);
    let mut agent = rewrite("名乗りを本人に替える", 5, json!({"--as": PERSON}));
    // 環境変数で渡された担当は、引数では替えられないので、外す。
    agent["env"] = json!({"set": {"KBP_FOR": "human"}, "remove": ["KBP_ACTOR"]});
    let unguarded = Unguarded::new("操作IDを新しくし、正しい件数の本人の呼び出しに替える")
        .fault(&["3回目"], renewed)
        .fault(
            &["違う件数"],
            rewrite("件数を正しくする", 4, json!({"--count": "4"})),
        )
        .fault(&["エージェントが消す"], agent)
        .falls(CHECKS[1], json!(["ok", false, []]))
        .falls(CHECKS[2], json!([false, 4]))
        .falls(CHECKS[4], json!(["ok", false, "ok", false, []]));
    let draft = Scenario::draft("S7-kbp-redact", &["IGK-3", "IGK-5", "IGK-6"], title);
    let draft = writing(draft.uses(&["wmh", "kbp"]))
        .fault(&["1回目"], row("保存の前に止める", 1, "stop_before"))
        .fault(&["2回目"], row("返事を捨てる", 2, "drop_reply"));
    draft.checks(&CHECKS).unguarded(unguarded).steps(move |t| {
        let stage = Stage::new(t, true)?;
        let ask = stage
            .person
            .ask("wmh", "引用のない文書を置く", &["doc", "add"]);
        let body = format!("控え書き {S}");
        let input = json!({"title": "架空の控え書き", "body": body, "state": "current"});
        let loose = first(&stage.change(ask.input(input))?, "doc")?;
        written(&stage)?;
        let backup = stage.backup("kbp")?;
        let ask = stage.person.ask("kbp", "消す前の位置", &["changes"]);
        let before = ask.run()?.reply()?["data"]["position"].clone();
        let op = t.id();
        let first = send(&stage, "1回目", &op, "7", S)?;
        let lost = send(&stage, "2回目", &op, "7", S)?;
        let last = send(&stage, "3回目", &op, "7", S)?;
        let real = &lost.real_reply()?;
        let shown = places(real);
        let found = list(&real["data"]["found"]).count();
        let [erased, backups] = ["erased", "backups_erased"].map(|name| &real["data"][name]);
        let seen = json!([found, erased, backups, kept(real, &loose, &shown).0]);
        t.check(CHECKS[0], &lost, seen, json!([7, true, 1, true]));
        let now = &last.reply()?;
        let same = result(now) == result(real);
        let seen = json!([told(&last), same, t.saying(&first, S)?]);
        t.check(CHECKS[1], &last, seen, json!(["ok", true, []]));
        let (here, gone) = kept(now, &loose, &shown);
        t.check(CHECKS[2], &last, json!([here, gone]), json!([true, 0]));
        let before = before.as_str().ok_or("位置がない")?;
        let words = ["changes", "--type", "redacted", "--after", before];
        let ask = stage.person.ask("kbp", "消した変化", &words);
        let changes = ask.run()?;
        let items = changes.whole()?["data"]["items"].clone();
        let mut refs: Vec<String> = list(&items).map(|one| one["ref"].to_string()).collect();
        let all = refs.len();
        refs.sort();
        refs.dedup();
        let seen = json!([all > 0, refs.len() == all, t.holding(S)?]);
        let left = json!([true, true, ["data/cosmos/main/underworld/wmh.sqlite3"]]);
        t.check(CHECKS[3], &changes, seen, left);

        t.mark(PERSON, Some(&stage.admin))?;
        let held = t.holding(W)?;
        let wrong = send(&stage, "違う件数", &t.id(), "2", W)?;
        let ask = ["redact", "--match", "-", "--reason", "架空の訳", "--as"];
        let ask = [&ask[..], &[stage.lead.as_str()]].concat();
        let ask = stage.agent.ask("kbp", "エージェントが消す", &ask);
        let denied = ask.op(&t.id()).stdin(W).run()?;
        let message = wrong.reply()?["error"]["message"].clone();
        let counted = message.as_str().is_some_and(|text| text.contains('4'));
        let still = t.holding(W)? == held;
        let said = t.saying(&wrong, W)?;
        let seen = json!([told(&wrong), counted, told(&denied), still, said]);
        let expected = json!(["blocked", true, "needs_person", true, []]);
        t.check(CHECKS[4], &denied, seen, expected);

        stage.restore("kbp", &backup)?;
        let again = send(&stage, "戻した後の呼び直し", &op, "7", S)?;
        let now = &again.reply()?;
        let (here, gone) = kept(now, &loose, &shown);
        let seen = json!([told(&again), result(now) == result(real), here, gone]);
        t.check(CHECKS[5], &again, seen, json!(["ok", true, true, 0]));
        Ok(())
    })
}
