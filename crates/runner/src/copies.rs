//! ほかの場所へ写した控えだけから戻すシナリオ（S8、約束の5章）。製品のデータと控えを、両方とも失う。
//!
//! 続けてもう一度、別の写しから戻す流れは、**見ていない**。飛ばす番号は経過秒の10倍から決まり、1000ずつ
//! 先に取るので、100秒以内に二度戻すと重なり得る（WMHが、設計の前提としている）。

use std::fs;

use serde_json::{Value, json};

use crate::actor::{in_order, list};
use crate::plan::{Allowed, Unguarded};
use crate::restore::{numbers, shows, text, told};
use crate::scenario::Scenario;
use crate::scenarios::{Stage, made};
use crate::trial::{Call, Step, Trial};
use crate::wmh::bare;

/// 台本の印。守りを外したときに、戻す写し。
const NEWER: &str = "<新しい写し>";
/// 版2、版3、戻した後に作る版の文。
const WORDS: [&str; 3] = ["架空の版2の文", "架空の版3の文", "架空の、戻した後の文"];
/// 作る呼び出しと、直す呼び出しの名前。
const EDITS: [&str; 4] = ["版1を作る", "版2を作る", "版3を作る", "もう一度直す"];
const CHECKS: [&str; 7] = [
    "失った後",
    "承知せずに戻した答え",
    "戻した答え",
    "戻した直後の版2と版3",
    "次の版が、版3より大きく、戻した後の文を持つ",
    "相手が持つ参照",
    // 並びは、答え、版2の文が出るか、戻した後の文が出るか。
    "相手が持つ参照を開く",
];

pub fn all() -> Vec<Scenario> {
    vec![
        scenario("S8-wmh-copy", "wmh"),
        scenario("S8-kbp-copy", "kbp"),
    ]
}

fn scenario(id: &'static str, product: &'static str) -> Scenario {
    let title = "版を直しながら控えを2回写し、データと控えを全部失って、古い写しから戻す";
    let row = json!({"name": "写しを替える", "product": product, "op": "backup restore", "times": 2,
                     "do": "rewrite_call", "input": {"set": {"$.place": NEWER}}});
    let unguarded = Unguarded::new("新しい方の写しから戻す")
        .fault(&["承知せずに戻す", "戻す"], row)
        .falls(CHECKS[3], json!(["ok", "lost"]))
        .falls(CHECKS[6], json!([["ok", "lost"], true, false]));
    let mut draft = Scenario::draft(id, &["IGK-1"], title).uses(&["wmh", "kbp"]);
    // 返事の形は照合されないので、使う項目は `revised` で読む。
    for at in EDITS.into_iter().filter(|_| product == "kbp") {
        let reason = "KBPだけが持つ操作（source add、source version）で、約束の一覧にない";
        let (kind, op, count) = ("unknown_op", "", 1);
        draft = draft.allow(Allowed {
            at,
            count,
            product,
            op,
            kind,
            reason,
        });
    }
    let guarded = draft.checks(&CHECKS).unguarded(unguarded);
    guarded.steps(move |t| copied(t, product))
}

fn copied(t: &Trial, product: &'static str) -> Step<()> {
    let stage = Stage::new(t, true)?;
    let Stage { person, agent, .. } = &stage;
    let source = |words: &str| json!({"class": "tool", "title": "架空の道具", "summary": words, "place": "<home>/tool"});
    let edit = |label, from: &str, words: &str| {
        let (words, input) = match product {
            "wmh" => (["task", "edit", bare(from)], json!({ "purpose": words })),
            _ => (["source", "version", from], source(words)),
        };
        let ask = person.ask(product, label, &words).op(&t.id());
        ask.input(input).run()?.succeeded()
    };
    let show = |product, label, refs: &[&str]| {
        let words = [&["show"], refs].concat();
        person.ask(product, label, &words).run()
    };

    let first = if product == "wmh" {
        stage.task()?
    } else {
        let add = person.ask("kbp", EDITS[0], &["source", "add"]);
        text(&made(&stage.change(add.input(source("架空の版1の文")))?))?
    };
    let older = stage.copy(product, 1)?;
    let second = revised(&edit(EDITS[1], &first, WORDS[0])?)?.0;
    t.mark(NEWER, Some(&stage.copy(product, 2)?))?;
    let third = revised(&edit(EDITS[2], &second, WORDS[1])?)?.0;
    let both = [&second, &third];
    let hold = if product == "wmh" {
        let ask = agent.ask("kbp", "相手が持つ", &["capture"]);
        ask.input(json!({"body": "架空の気づき", "refs": both}))
    } else {
        let ask = person.ask("wmh", "相手が持つ", &["task", "add"]);
        ask.input(json!({"title": "架空の作業", "inputs": both}))
    };
    let holder = text(&made(&stage.change(hold)?))?;

    t.lose(product)?;
    let lost = show(product, "失った後", &[&second])?;
    t.check(CHECKS[0], &lost, told(&lost), "unavailable");
    let restore = |label, input| stage.restore_from(product, label, input);
    let refused = restore("承知せずに戻す", json!({ "place": older }))?;
    t.check(CHECKS[1], &refused, told(&refused), "blocked");
    let restored = restore("戻す", json!({"place": older, "accept_loss": true}))?;
    let expected = json!(["ok", "skipped"]);
    t.check(CHECKS[2], &restored, numbers(&restored), expected);

    let base = bare(&first).to_owned();
    let after = show(product, "戻した直後", &[&second, &third, &base])?;
    let items = in_order(&after.whole()?["data"]["items"], &[&second, &third, &base])?;
    let states = |items: &[Value]| items.iter().map(|i| i["status"].clone()).collect::<Value>();
    let lost = json!(["lost", "lost"]);
    t.check(CHECKS[3], &after, states(&items[..2]), lost.clone());
    // 飛ばした番号は、戻した時刻で変わる。
    t.learn_number(&items[0]["rev"]);
    let next = edit(
        EDITS[3],
        &format!("{base}@{}", items[2]["version"]),
        WORDS[2],
    )?;
    let (next_ref, number) = revised(&next)?;
    let item = &next.reply()?["data"]["items"][0];
    t.learn_number(&item["version"]);
    t.learn_number(&item["rev"]);
    let current = show(product, "次の版を開く", &[&next_ref])?;
    let found = json!([number > 3, shows(&current, WORDS[2])?]);
    t.check(CHECKS[4], &current, found, json!([true, true]));

    let other = if product == "wmh" { "kbp" } else { "wmh" };
    let holder = show(other, "相手の記録を読む", &[&holder])?;
    let detail = holder.whole()?["data"]["items"][0]["detail"].clone();
    // KBPは参照を、WMHは参照と印の組を並べる。
    let held = list(&detail["refs"]).chain(list(&detail["inputs"]).map(|i| &i["ref"]));
    let held: Vec<&Value> = held.collect();
    t.check(CHECKS[5], &holder, json!(held), json!(both));
    let opened = show(product, "相手が持つ参照を開く", &[&second, &third])?;
    let items = in_order(&opened.whole()?["data"]["items"], &both)?;
    let found = [shows(&opened, WORDS[0])?, shows(&opened, WORDS[2])?];
    let found = json!([states(&items), found[0], found[1]]);
    t.check(CHECKS[6], &opened, found, json!([lost, false, false]));
    Ok(())
}

impl Stage<'_> {
    /// 控えを、場所の中の `copies/<番号>` に写し、そのファイルの場所を返す。
    pub(crate) fn copy(&self, product: &'static str, number: u8) -> Step<String> {
        let to = self.t.place.dir.join(format!("copies/{number}"));
        fs::create_dir_all(&to).map_err(|e| format!("写す先を作れない: {e}"))?;
        let label = format!("写す{number}");
        let ask = self.person.ask(product, &label, &["backup", "create"]);
        let made = self.change(ask.input(json!({ "to": to })))?;
        let place = text(&made["data"]["backup"]["place"])?;
        // 製品は、同じ場所を、違う区切りで返すことがある。
        let name = copy_name(&place);
        self.t.learn(name);
        self.t.learn(&name.replace('/', r"\"));
        Ok(place)
    }
}

/// 直した返事にある、新しい版の参照と番号。中継役が形を見ない操作もあるので、読めなければ誤りにする。
fn revised(call: &Call) -> Step<(String, u64)> {
    let item = call.reply()?["data"]["items"][0].clone();
    let entry = text(&item["ref"])?;
    let number = item["version"].as_u64();
    let number = number.filter(|n| entry.ends_with(&format!("@{n}")));
    let number = number.ok_or_else(|| format!("新しい版を読めない: {item}"))?;
    Ok((entry, number))
}

/// 写しの場所のうち、毎回変わる所。戻すときに、入力に出る。
///
/// 名前には時刻の分までしか入らないので、2つの写しは、同じ分に作れば同じ名前、分をまたげば違う名前に
/// なる。どちらでも別の値と分かるように、写す先の番号から後を取る。
fn copy_name(place: &str) -> &str {
    let name = place.rfind(['/', '\\']).unwrap_or(0);
    let folder = place[..name].rfind(['/', '\\']).map_or(0, |at| at + 1);
    &place[folder..]
}

/// 分をまたいで写しても、同じ分に写したときと、同じ結果になる。
#[test]
fn copies_made_across_a_minute_level_the_same() {
    let leveled = |minutes: [u32; 2]| {
        let places =
            [1, 2].map(|n| format!(r"C:\t\copies\{n}\kbp-20300401-10{}.db", minutes[n - 1]));
        let mut leveler = crate::same::Leveler::new(r"C:\t");
        places.iter().for_each(|at| leveler.learn(copy_name(at)));
        // 2つ目を使った後に、IDが出る。
        let row = json!([places[1], places[0], "01QAP8QZ005JY9NP39HYAA8SAG"]);
        leveler.find(&row);
        leveler.value(&row)
    };
    assert_eq!(leveled([30, 30]), leveled([30, 31]));
}
