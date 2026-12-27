//! KBPを索引のために読むと、1件の中に、その件の値より厳しい題、文、参照がない（S4、IGK-4）。
//!
//! 知識、投入、変更案、資料で、WMHと同じように見る。作り方は、送れない資料を元や根拠にする、理由や
//! 抜粋だけが送れない、送れない側から結ぶ、など。

use crate::collections::{Shelf, collecting, rules};
use crate::indexing::{Index, Table, scenario};
use crate::plan::Allowed;
use crate::scenario::{Draft, Scenario};
use crate::sends::{proposing, sourcing};
use crate::staging::{Row, World};
use crate::trial::Step;

/// 資料と、WMHの送れない文書。KBPは、取り込み元と一緒にWMHの文書も読むので、その値を知っている。
#[rustfmt::skip]
pub(crate) const SOURCES: &[Row] = &[
    ("source add", 'P', r#"{"class": "paper", "title": "MKssT", "summary": "MKssS", "place": "MKssP", "caution": "MKssC", "terms": "MKssM", "ai": {"all": "allow", "except": {"codex": "deny"}}}"#, "資料封"),
    ("source add", 'P', r#"{"class": "paper", "title": "資料", "summary": "要点", "place": "棚"}"#, "資料開"),
    ("wmh doc add", 'P', r#"{"title": "MKwdT", "body": "MKwdB", "state": "current", "ai": {"all": "allow", "except": {"codex": "deny"}}}"#, "W文書"),
];

/// 取り込み元の文書。`docs/s/` は `codex` に送れない。
const FILES: &[(&str, &str)] = &[
    ("docs/open.md", "# 開いた文書\n\n開いた段落。\n"),
    ("docs/s/sealed.md", "# MKgitT\n\nMKgitB の段落。\n"),
];

/// 取り込み元を登録して読み直し、2つの文書の参照に名前を付ける。
pub(crate) fn shelve<'t>(world: &mut World<'_, 't>) -> Step<Shelf<'t>> {
    let stage = world.stage;
    let shelf = Shelf::lay(stage.t.place, "shelf", FILES)?;
    let kept = rules(&[("docs/s/**", &["codex"]), ("docs/**", &[])]);
    stage.collect("取り込み元を登録", &shelf, &[], kept)?;
    stage.sync("読み直す")?.succeeded()?;
    let head = shelf.git(&["rev-parse", "HEAD"])?;
    let root = shelf.git(&["rev-list", "--max-parents=0", "HEAD"])?;
    for (name, path) in [("Git封", "docs/s/sealed.md"), ("Git開", "docs/open.md")] {
        let on = format!("git:{}@{}:{path}", root.trim(), head.trim());
        world.name(name, &on);
    }
    for mark in ["MKgitT", "MKgitB"] {
        let limit = crate::planted::Limit::new(&["codex"], "none");
        world.planted.word(mark, limit);
    }
    Ok(shelf)
}

#[rustfmt::skip]
const ROWS: &[Row] = &[
    ("proposal add", 'L', "title: MKksT\nsummary: MKksS\nbody: MKksB\ntopics: [MKksP]\ncues: [MKksC]\nbasis: [$資料封$@1]", "案K封 K封"),
    ("proposal add", 'L', "title: 青磁の開いた知識", "案K開 K開"),
    // 根拠と、その抜粋、注記、理由。
    ("proposal add", 'L', "title: 青磁の根拠を持つ知識", "案K根拠 K根拠"),
    ("evidence add $K根拠$@1 --ref $資料封$@1 --role 裏付け --depth 二次資料 --reason MKevR --excerpt MKevX --note MKevN", 'L', "", "案根拠追加封"),
    ("proposal add", 'L', "title: 青磁の補足を持つ知識", "案K補足 K補足"),
    ("evidence add $K補足$@1 --ref $資料開$@1 --role 裏付け --depth 二次資料 --reason MKntR --excerpt 抜粋 --note MKntN", 'X', "", "案補足追加封"),
    ("proposal add", 'L', "title: 青磁のGitを根拠にする知識", "案Kギット Kギット"),
    ("evidence add $Kギット$@1 --ref $Git封$#line=3 --role 裏付け --depth 二次資料 --reason 架空の理由", 'L', "", "案ギット追加封"),
    // 送れない側から、開いた知識へ結ぶ。
    ("proposal add", 'L', "title: 青磁の結ばれる知識", "案K相手 K相手"),
    ("proposal add", 'L', "title: MKatT\nbasis: [$資料封$@1]\nrelations: [\"矛盾|$K相手$@1\"]", "案K矛盾封 K矛盾封"),
    // `public` にして、開いた資料を根拠にする。
    ("proposal add", 'L', "title: 青磁の公開の知識", "案K外 K公"),
    ("proposal add", 'L', "---\naction: scope\ntarget: $K公$@1\nabout: 公開\nreason: 架空の理由\nai:\nexternal: public\n---\n", "案外向け -"),
    ("evidence add $K公$@1 --ref $資料開$@1 --role 裏付け --depth 二次資料 --reason 架空の理由 --excerpt 抜粋", 'L', "", "案外根拠"),
    // 変更案と投入。
    ("proposal add", 'L', "title: 開いた案\nevidence: [\"$資料封$@1 | 裏付け | 二次資料 | MKpaX\"]\nrelations: [\"前提|$K封$@1\"]", "案根拠封"),
    ("proposal add", 'L', "title: MKpsT\nabout: MKpsA\nreason: MKpsR\nbasis: [$資料封$@1]", "案封"),
    ("capture", 'L', r#"{"body": "MKenB", "ai": {"all": "allow", "except": {"codex": "deny"}}}"#, "E封"),
    ("capture --source $W文書$@1", 'L', r#"{"body": "開いた投入の発端"}"#, "E発端W"),
];

fn prepare(world: &mut World) -> Step<()> {
    world.lay(SOURCES)?;
    shelve(world)?;
    world.lay(ROWS)
}

/// 表で名前を付けた対象と、取り込み元の2つの文書の読み方。
pub(crate) fn reads(rows: &[Row]) -> Vec<&'static str> {
    let rows: Vec<&Row> = SOURCES.iter().chain(rows).collect();
    let names = rows.iter().flat_map(|row| row.3.split_whitespace());
    let names = names.filter(|name| *name != "-");
    let names: Vec<&str> = names.chain(["Git封", "Git開"]).collect();
    let refs: Vec<String> = names.iter().map(|name| format!("${name}$")).collect();
    let mut reads = Vec::new();
    for some in refs.chunks(50) {
        let some = some.join(" ");
        reads.extend([format!("resolve {some}"), format!("show {some}")]);
    }
    for name in &names {
        let read = match name.starts_with('案') {
            true => format!("proposal show ${name}$"),
            false => format!("links ${name}$"),
        };
        reads.push(read);
    }
    let inputs: String = rows.iter().map(|row| [row.0, row.2].join(" ")).collect();
    let marks = inputs.split(|c: char| !c.is_ascii_alphanumeric());
    let marks = marks.filter(|word| word.starts_with("MK"));
    let words = ["青磁", "架空", "MKgitB"].into_iter().chain(marks);
    reads.extend(words.map(|word| format!("search {word} --limit 50 --all")));
    reads.into_iter().map(|read| &*read.leak()).collect()
}

/// 約束の一覧にない操作。
pub(crate) fn allowed(mut draft: Draft, rows: &[Row]) -> Draft {
    draft = collecting(draft, &["取り込み元を登録", "読み直す"]);
    for (n, row) in SOURCES.iter().chain(rows).enumerate() {
        let at: &'static str = format!("用意{}", n + 1).leak();
        match row.0 {
            "source add" => draft = draft.allow(sourcing(at)),
            "proposal add" => draft = draft.allow(proposing(at)),
            words if words.starts_with("evidence add ") => {
                let reason = "KBPだけが持つ操作（evidence add）で、約束の一覧にない";
                draft = draft.allow(Allowed {
                    reason,
                    ..proposing(at)
                });
            }
            _ => {}
        }
    }
    draft
}

/// 送れないと分かっている発端は、伏せて、名前を示す（約束の4章）。
const HIDDEN: Table = &[("E発端W", "source")];

const LOST: Table = &[];

/// 送れる側から付いた印は、索引でも出る。
const KEPT_MARKS: Table = &[("K矛盾封", "conflict has_conflict")];
const ALL_MARKS: Table = &[
    ("K相手", "conflict has_conflict"),
    ("K矛盾封", "conflict has_conflict"),
];

pub fn all() -> Vec<Scenario> {
    vec![scenario(Index {
        id: "S4-index-kbp",
        title: "KBPを索引のために読むと、1件の中に、その件の値より厳しい題、文、参照がない",
        product: "kbp",
        sealing: "資料封",
        prepare,
        reads: reads(ROWS),
        hidden: HIDDEN,
        unnamed: &[],
        lost: LOST,
        lost_ops: "",
        // K相手には、送れない知識が矛盾を付けている。索引では、印も `hidden` の名前も出ない。
        marks: (KEPT_MARKS, ALL_MARKS),
        allows: |draft| allowed(draft, ROWS),
    })]
}
