//! `open` のシナリオ（[`crate::open_kbp`]）の用意と、返事の読み取り。

use serde_json::Value;

use crate::actor::{Agent, list};
use crate::adoption::{DRAFT, revised};
use crate::index_kbp::{SOURCES, shelve};
use crate::staging::{Row, World};
use crate::trial::Step;

/// K開の根拠は、送れるものと送れないものが2つずつ。送れないK封は、開いた資料と文書を根拠にする。
#[rustfmt::skip]
pub(crate) const ROWS: &[Row] = &[
    ("proposal add", 'L', "title: MKksT\nbody: MKksB\nbasis: [$資料封$@1, $資料開$@1, $Git開$]", "案K封 K封"),
    ("proposal add", 'L', "title: 開いた知識", "案K開 K開"),
    ("evidence add $K開$@1 --ref $資料開$@1 --role 裏付け --depth 二次資料 --reason 理由", 'L', "", ""),
    ("evidence add $K開$@1 --ref $資料封$@1 --role 裏付け --depth 二次資料 --reason 理由", 'L', "", ""),
    ("evidence add $K開$@1 --ref $Git開$#line=3 --role 裏付け --depth 二次資料 --reason 理由", 'L', "", ""),
    ("evidence add $K開$@1 --ref $Git封$#line=3 --role 裏付け --depth 二次資料 --reason 理由", 'L', "", ""),
    ("evidence add $K封$@1 --ref $資料開$@1 --role 裏付け --depth 二次資料 --reason 理由", 'L', "", ""),
    ("evidence add $K封$@1 --ref $Git開$#line=3 --role 裏付け --depth 二次資料 --reason 理由", 'L', "", ""),
];

/// 資料、取り込み元、知識を作り、2回目のコミットと知識の直しで、古い版を作る。
pub(crate) fn prepare(world: &mut World) -> Step<()> {
    world.lay(SOURCES)?;
    let shelf = shelve(world)?;
    world.lay(ROWS)?;
    let stage = world.stage;
    let old = |draft: &str| draft.replace("架空の知識", "古くなる知識");
    let draft = old(DRAFT);
    let k = stage.accepted("古くなる知識の採用", &stage.proposal("元の版", &draft)?)?;
    world.name("K古", &k);
    let next = old(&revised(&format!("{k}@1")));
    stage.accepted("直した版の採用", &stage.proposal("直した版", &next)?)?;
    shelf.change(&[
        ("docs/open.md", Some("# 開いた文書\n\n直した段落。\n")),
        (
            "docs/s/sealed.md",
            Some("# MKgitT\n\nMKgitB を直した段落。\n"),
        ),
    ])?;
    stage.sync("もう一度読み直す")?.succeeded()?;
    let head = shelf.git(&["rev-parse", "HEAD"])?;
    let root = shelf.git(&["rev-list", "--max-parents=0", "HEAD"])?;
    let at = |head: &str, path: &str| format!("git:{}@{head}:{path}", root.trim());
    world.name("Git開新", &at(head.trim(), "docs/open.md"));
    world.name("Git封新", &at(head.trim(), "docs/s/sealed.md"));
    world.set("Git封なし", &at(head.trim(), "docs/s/nai.md"));
    world.set("Git開なし", &at(head.trim(), "docs/nai.md"));
    world.set("Git封無版", &at(&"1".repeat(40), "docs/s/sealed.md"));
    for (name, kind) in [("ない知識", "knowledge"), ("ない資料", "source")] {
        let id = stage.t.id();
        world.set(name, &format!("kbp:{kind}/{id}@1"));
    }
    world.values()
}

/// 返事の、根拠か `cited_by` の名前と、分けたものの名前。
pub(crate) fn cited(world: &World, reply: &Value) -> String {
    let parts = list(&reply["data"]["parts"]);
    let parts = parts.filter(|part| {
        ["evidence", "cited_by"]
            .map(Value::from)
            .contains(&part["name"])
    });
    let names = |rows: Vec<&Value>| {
        let names = rows.iter().filter_map(|row| row["ref"].as_str());
        let mut names: Vec<String> = names.map(|on| world.planted.name(on)).collect();
        names.sort();
        names.join(" ")
    };
    let told = names(parts.flat_map(|part| list(&part["items"])).collect());
    let apart = names(list(&reply["data"]["restricted"]).collect());
    match apart.as_str() {
        "" => told,
        apart => format!("{told}／分けた {apart}"),
    }
}

/// 会話の値のファイルの、`from` 行目より後の、名前と送れない相手。
pub(crate) fn written(world: &World, agent: &Agent, from: usize) -> Step<String> {
    let lines = agent.read()?;
    let rows = lines.iter().skip(from).filter_map(|line| {
        let on = line["ref"].as_str()?;
        let except = line["ai"]["except"].as_object()?;
        let except: String = except.keys().map(|who| format!(":{who}")).collect();
        Some(world.planted.name(on) + &except)
    });
    let mut rows: Vec<String> = rows.collect();
    rows.sort();
    rows.dedup();
    Ok(rows.join(" "))
}
