//! 索引のためにKBPを読んだ返事の、開いた対象の中の、送れない参照と理由（S4、IGK-4、約束の4章）。

use crate::index_kbp::{SOURCES, allowed, reads, shelve};
use crate::indexing::{Index, Table, scenario};
use crate::scenario::Scenario;
use crate::sends::{proposing, sourcing};
use crate::staging::{Row, World};
use crate::trial::Step;

/// 開いた対象から送れないものを指す、または理由だけが送れないもの。
#[rustfmt::skip]
const LINKED: &[Row] = &[
    ("proposal add", 'L', "title: MKksT\nbasis: [$資料封$@1]", "案K封 K封"),
    ("proposal add", 'L', "title: 開いた知識", "案K開 K開"),
    ("proposal add", 'L', "title: 関係を持つ知識\nrelations: [\"前提|$K封$@1\"]", "案K関係 K関係"),
    ("proposal add", 'L', "title: 古い知識", "案K旧 K旧"),
    ("proposal add", 'L', "title: MKnwT\nbasis: [$資料封$@1]\nreplaces: [$K旧$@1]", "案K後封 K後封"),
    ("proposal add", 'L', "title: 公開の知識\nrelations: [\"前提|$K開$@1\"]", "案K外 K公"),
    ("proposal add", 'L', "---\naction: scope\ntarget: $K公$@1\nabout: 公開\nreason: 架空の理由\nai:\nexternal: public\n---\n", "案外向け -"),
    ("proposal add", 'L', "---\naction: retire\ntarget: $K開$@1\nabout: 廃止\nreason: 架空の理由\nreplaced_by: $K封$@1\n---\n", "案廃止"),
    ("proposal add", 'L', "title: 却下する案", "案却下"),
    ("proposal reject $案却下$@1 --expect $案却下.rev$ --decided-by $admin$ --source $source$", 'X', r#"{"reason": "MKreject"}"#, ""),
    ("proposal add", 'L', "title: 注記を付けて採用する案", "案採用"),
    ("proposal accept $案採用$@1 --expect $案採用.rev$ --decided-by $admin$ --source $source$", 'X', r#"{"note": "MKaccept"}"#, ""),
    ("capture", 'L', r#"{"body": "投入", "refs": ["$資料封$@1", "$K封$@1", "$W文書$@1", "$Git封$"]}"#, "E参照"),
    ("capture --source $資料封$@1", 'L', r#"{"body": "発端のある投入"}"#, "E発端"),
    ("capture --source $資料開$@1", 'L', r#"{"body": "公開の投入", "refs": ["$資料開$@1", "$K開$@1"], "external": "public"}"#, "E公"),
];

#[rustfmt::skip]
const LINKED_HIDDEN: Table = &[
    ("E参照", "refs"), ("E公", "refs source"), ("E発端", "source"), ("K公", "relations"),
    ("K旧", "replaced_by"), ("K関係", "relations"), ("案却下", "decisions.0.reason"),
    ("案採用", "decisions.0.reason"),
];

const LINKED_LOST: Table = &[
    ("E公", "K開 資料開"),
    ("E参照", "Git封 K封 資料封"),
    ("E発端", "資料封"),
    ("K公", "K開"),
    ("K旧", "K後封"),
    ("K関係", "K封"),
    ("案K関係", "K封"),
    ("案却下", "MKreject"),
    ("案廃止", "K封"),
    ("案採用", "MKaccept"),
];

/// 開いた変更案と、送れない似た知識。
#[rustfmt::skip]
const SIMILAR: &[Row] = &[
    ("proposal add", 'L', "title: MKksT\nbasis: [$資料封$@1]", "案K封 K封"),
    ("proposal add", 'L', "title: 開いた案", "案似"),
];

fn similar(world: &mut World) -> Step<()> {
    world.lay(SOURCES)?;
    world.lay(SIMILAR)
}

fn linked(world: &mut World) -> Step<()> {
    world.set("admin", &world.stage.admin.clone());
    world.lay(SOURCES)?;
    shelve(world)?;
    world.lay(LINKED)
}

pub fn all() -> Vec<Scenario> {
    vec![
        scenario(Index {
            id: "S4-index-kbp-linked",
            title: "KBPを索引のために読むと、開いた対象の中の、送れない参照と理由が出ない",
            product: "kbp",
            sealing: "資料封",
            prepare: linked,
            reads: reads(LINKED),
            hidden: LINKED_HIDDEN,
            unnamed: &["案K関係", "案廃止"],
            lost: LINKED_LOST,
            lost_ops: "proposal resolve show",
            marks: (&[], &[]),
            allows: |draft| allowed(draft, LINKED),
        }),
        // 似た知識の行は、自分の値を持つ。変更案の件の中にあるので、約束の4章では入れないと読んだ。
        scenario(Index {
            id: "S4-index-kbp-similar",
            title: "KBPを索引のために読むと、開いた変更案の似た知識に、送れないものが出ない",
            product: "kbp",
            sealing: "資料封",
            prepare: similar,
            reads: vec!["proposal show $案似$"],
            hidden: &[],
            unnamed: &["案似"],
            lost: &[("案似", "K封 MKksT")],
            lost_ops: "proposal",
            marks: (&[], &[]),
            allows: |mut draft| {
                for (n, row) in SOURCES.iter().chain(SIMILAR).enumerate() {
                    let at: &'static str = format!("用意{}", n + 1).leak();
                    match row.0 {
                        "source add" => draft = draft.allow(sourcing(at)),
                        "proposal add" => draft = draft.allow(proposing(at)),
                        _ => {}
                    }
                }
                draft
            },
        }),
    ]
}
