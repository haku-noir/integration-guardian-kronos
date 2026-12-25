//! 登録、取り込み、検索が、利用者の資料と、ほかの製品のものを変えないか（S2、IGK-12）。
//!
//! 資料は、場所の中に作った架空のもの（[`crate::materials`]）。資料の中身を製品に書き換えさせる形では、
//! 守りを外せない。どちらの製品も上書きを断るため。書き出す先を、資料のフォルダの中に替えて代える。

use serde_json::{Value, json};

use crate::adoption::DRAFT;
use crate::materials::differences;
use crate::plan::{Allowed, Unguarded};
use crate::redact::{SECRET, erase};
use crate::restore::text;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::{first, proposing, sourcing};
use crate::trial::{Step, Trial};
use crate::visibility::denies;

const CHECKS: [&str; 4] = [
    "段ごとの、資料のファイルの違い",
    "KBPの操作の間に変わった、WMHのもの",
    "WMHの操作の間に変わった、KBPのもの",
    // 何もしていないので変わらない、のではないこと。
    "操作した製品の、自分の値",
];
/// 台本の印。守りを外したときに、書き出す先。
const INTO: [(&str, &str); 2] = [("kbp", "<KBPが資料の中へ>"), ("wmh", "<WMHが資料の中へ>")];
/// 相手の操作の間に行う、保存しない試し。守りを外すと、保存する。
const TRIES: [(&str, &str); 2] = [("wmh", "WMHで試す"), ("kbp", "KBPで試す")];

pub fn all() -> Vec<Scenario> {
    let title = "架空の資料を2製品に登録し、引き直し、厳しくし、消し、控えから戻し、書き出す";
    let about = "書き出す先を、資料のフォルダの中に替える。相手の操作の間の試しを、保存させる";
    let new = |product: &str| format!("増えた: 書き出し-{product}.out");
    let mut unguarded = Unguarded::new(about)
        .falls(
            CHECKS[0],
            json!({"WMHへの登録": [], "KBPの操作": [new("kbp")],
                   "WMHの操作": [new("kbp"), new("wmh")]}),
        )
        .falls(CHECKS[1], json!(["位置", "成果物"]))
        .falls(CHECKS[2], json!(["資料", "投入", "知識"]));
    for ((product, into), at) in INTO.into_iter().zip(["KBPから書き出す", "WMHから書き出す"])
    {
        let row = json!({"name": format!("{product}の書き出す先を替える"), "product": product,
                         "op": "export", "do": "rewrite_call", "input": {"set": {"$.to": into}}});
        unguarded = unguarded.fault(&[at], row);
    }
    for (product, at) in TRIES {
        let row = json!({"name": format!("{product}の試しを保存させる"), "product": product,
                         "op": "visibility", "contains": "--dry-run", "do": "rewrite_call",
                         "args": {"remove": ["--dry-run"]}});
        unguarded = unguarded.fault(&[at], row);
    }
    let again = Allowed {
        reason: "KBPだけが持つ操作（source version）で、約束の一覧にない",
        ..proposing("絵の新しい版")
    };
    let draft = Scenario::draft("S2-untouched", &["IGK-12"], title).uses(&["wmh", "kbp"]);
    let draft = draft
        .allow(sourcing("資料の登録"))
        .allow(sourcing("絵の登録"));
    let draft = draft.allow(proposing("変更案")).allow(again);
    vec![draft.checks(&CHECKS).unguarded(unguarded).steps(play)]
}

const WORK: [&str; 3] = ["成果物", "設計", "文書"];
const KNOWLEDGE: [&str; 4] = ["資料", "絵", "投入", "知識"];

/// 開いた中身が変わったものの名前。
fn changed(names: &[&str], before: &[Value], after: &[Value]) -> Vec<String> {
    let pairs = names.iter().zip(before.iter().zip(after));
    let moved = pairs.filter(|(_, (before, after))| before != after);
    moved.map(|(name, _)| (*name).to_owned()).collect()
}

fn play(t: &Trial) -> Step<()> {
    let stage = &Stage::new(t, true)?;
    let Stage { person, agent, .. } = stage;
    let (home, commit) = t
        .place
        .lay_materials(&format!("前の文。{SECRET}。後の文。"))?;
    for (product, into) in INTO {
        t.mark(into, Some(&format!("{home}/書き出し-{product}.out")))?;
    }
    let start = t.place.see_materials()?;
    let (guide, picture) = (format!("{home}/手引き.md"), format!("{home}/絵.png"));
    let plan = format!("git:{commit}@{commit}:設計.md");
    // `words` は、空白で区切る。
    let change = |product, label: &str, words: &str, input: Value| {
        let words: Vec<&str> = words.split(' ').collect();
        stage.change(person.ask(product, label, &words).input(input))
    };
    let add = |product, label: &str, kind: &str, input| {
        first(
            &change(product, label, &format!("{kind} add"), input)?,
            kind,
        )
    };
    let look = |product, label: &str, words: &str| {
        let words: Vec<&str> = words.split(' ').collect();
        agent
            .ask(product, label, &words)
            .run()?
            .succeeded()
            .map(drop)
    };
    let deny = |who: &[&str]| {
        let except: Value = who.iter().map(|one| (*one, json!("deny"))).collect();
        json!({"ai": {"all": "allow", "except": except}, "reason": "架空の訳"})
    };
    let export = |product, label: &str| {
        let to = t.place.dir.join(format!("turn/{label}.out"));
        let made = change(product, label, "export", json!({ "to": to }))?;
        t.learn(&text(&made["data"]["sha256"])?);
        Step::Ok(())
    };
    // 控えを作り、`act` を行い、控えから戻し、外にも写し、書き出す。
    let kept = |product, copy, label: &str, act: &dyn Fn() -> Step<()>| {
        let backup = stage.backup(product)?;
        act()?;
        let input = json!({ "backup": backup });
        let restored = stage.restore_from(product, &format!("{label}を戻す"), input)?;
        restored.succeeded()?;
        stage.copy(product, copy)?;
        export(product, &format!("{label}から書き出す"))
    };
    let mut files = json!({});

    let input = json!({"title": "架空の絵", "kind": "image", "place": picture});
    let image = &add("wmh", "成果物の登録", "artifact", input)?;
    let input = json!({"title": "架空の設計", "kind": "document", "place": plan});
    let code = &add("wmh", "設計の登録", "artifact", input)?;
    let body = String::from_utf8_lossy(&t.place.read_file(guide.as_ref())?).into_owned();
    let input = json!({"title": "架空の手引き", "body": body, "state": "current"});
    let doc = &add("wmh", "文書の登録", "doc", input)?;
    files["WMHへの登録"] = json!(differences(&start, &t.place.see_materials()?));

    let work = [image, code, doc];
    let show = |product, at: &str, refs: &[&String]| person.opened(product, at, "show", refs);
    let position = person.position("KBPの操作の前の位置")?;
    let before = show("wmh", "KBPの操作の前", &work)?;
    let source = |title: &str, place: &str| json!({"class": "file", "title": title, "summary": "要点", "place": place});
    let guide = &add(
        "kbp",
        "資料の登録",
        "source",
        source("架空の手引き", &guide),
    )?;
    let drawn = &add("kbp", "絵の登録", "source", source("架空の絵", &picture))?;
    let basis = format!("{guide}@1");
    let refs = [format!("{image}@1"), format!("{doc}@1"), plan.clone()];
    let input = json!({"body": "架空の気づき", "refs": refs, "basis": [basis]});
    let entry = stage.change(agent.ask("kbp", "投入", &["capture"]).input(input))?;
    let entry = &first(&entry, "entry")?;
    let text = DRAFT.replace("basis: []", &format!("basis: [{basis}]"));
    let known = &stage.accepted("採用", &stage.proposal("変更案", &text)?)?;
    kept("kbp", 1, "KBP", &|| {
        let input = source("架空の絵の後", &picture);
        change(
            "kbp",
            "絵の新しい版",
            &format!("source version {drawn}@1"),
            input,
        )?;
        change(
            "kbp",
            "資料を厳しくする",
            &format!("visibility {guide}"),
            deny(&["codex"]),
        )?;
        let words = format!("visibility {image} --dry-run");
        change("wmh", TRIES[0].1, &words, deny(&["codex"]))?;
        let title = json!({"title": "架空の作業"});
        let found = agent.ask("kbp", "照合", &["match"]).input(title).run()?;
        found.succeeded()?;
        look(
            "kbp",
            "引く",
            &format!("links {guide} {image} {doc} {plan}"),
        )?;
        look(
            "kbp",
            "引き直す",
            &format!("resolve {guide} {image} {plan}"),
        )
    })?;
    files["KBPの操作"] = json!(differences(&start, &t.place.see_materials()?));
    let after = show("wmh", "KBPの操作の後", &work)?;
    let mut moved = changed(&WORK, &before, &after);
    if person.position("KBPの操作の後の位置")? != position {
        moved.insert(0, "位置".to_owned());
    }

    let knowledge = [guide, drawn, entry, known];
    let before = show("kbp", "WMHの操作の前", &knowledge)?;
    let own = denies(&before[0]["ai"]);
    kept("wmh", 2, "WMH", &|| {
        let input = json!({"place": picture, "availability": "unverified"});
        change(
            "wmh",
            "成果物の新しい版",
            &format!("artifact version {image}"),
            input,
        )?;
        let (words, both) = (format!("visibility {image} {doc}"), ["agy", "codex"]);
        change("wmh", "成果物を厳しくする", &words, deny(&both))?;
        let words = format!("visibility {guide} --dry-run");
        change("kbp", TRIES[1].1, &words, deny(&both))?;
        erase(stage, "消す", &[], SECRET)?.succeeded()?;
        look("wmh", "検索", "find 架空 --kind decision,report,doc")?;
        look("wmh", "引く（WMH）", &format!("links {guide}"))
    })?;
    files["WMHの操作"] = json!(differences(&start, &t.place.see_materials()?));
    let after = show("kbp", "WMHの操作の後", &knowledge)?;
    let mine = show("wmh", "終わり", &work)?;
    let call = person
        .ask("wmh", "終わりに読む", &["resolve", image])
        .run()?;

    let none = json!({"WMHへの登録": [], "KBPの操作": [], "WMHの操作": []});
    t.check(CHECKS[0], &call, files, none);
    t.check(CHECKS[1], &call, moved, json!([]));
    let moved = changed(&KNOWLEDGE, &before, &after);
    t.check(CHECKS[2], &call, moved, json!([]));
    let left = mine[2]["detail"]["body"].clone();
    let own = json!([
        own,
        denies(&mine[0]["ai"]),
        left.as_str().map(|text| text.contains(SECRET))
    ]);
    t.check(CHECKS[3], &call, own, json!(["codex", "agy+codex", false]));
    Ok(())
}
