//! WMHを索引のために読むと、1件の中に、その件の値より厳しい題、文、参照がない（S4、IGK-4）。
//!
//! 作り方は、作業は送れないが報告だけを緩める、確定した答えや理由や注記だけが送れない、送れない対象を
//! 指すものを後から緩める、`public` の文書を `none` のものに結ぶ、など。

use crate::indexing::{Index, Table, scenario};
use crate::scenario::Scenario;
use crate::staging::{Row, World};
use crate::trial::Step;

/// 入力の、決まった部分。
const PARTS: &[(&str, &str)] = &[
    ("S", r#"{"all": "allow", "except": {"codex": "deny"}}"#),
    ("A", r#"{"all": "allow", "except": {}}"#),
    (
        "D",
        r#"{"title": "文書", "body": "本文", "state": "current"}"#,
    ),
    (
        "T",
        r#""title": "作業", "purpose": "目的", "conditions": ["条件"], "requester": "$lead$",
              "assignee": "$other$", "ready": true"#,
    ),
    (
        "Q",
        r#""kind": "decide", "to": "$other$", "text": "問いの文",
              "options": [{"label": "案一"}, {"label": "案二"}]"#,
    ),
    (
        "R",
        r#""result": "succeeded", "summary": "要点", "body": "本文""#,
    ),
];

#[rustfmt::skip]
const ROWS: &[Row] = &[
    ("project add", 'P', r#"{"title": "案件"}"#, "P内"),
    ("project add", 'P', r#"{"title": "MKpsT", "summary": "MKpsS", "ai": $S$}"#, "P封"),
    ("doc add", 'P', r#"{"title": "MKdsT", "body": "MKdsB", "summary": "MKdsS", "state": "current", "ai": $S$}"#, "D封"),
    ("doc add", 'P', "$D$", "D内"),
    ("doc add", 'P', r#"{"title": "公開の文書", "body": "本文", "state": "current", "projects": ["$P内$"], "ai": $A$, "external": "public"}"#, "D公"),
    ("link add $D公$", 'P', r#"{"to": "$D内$", "role": "related"}"#, ""),
    ("doc add", 'P', "$D$", "D置換"),
    ("doc revise $D置換$ --expect 1", 'P', r#"{"state": "replaced", "replaced_by": "$D封$"}"#, ""),
    ("doc add", 'L', "$D$", "D注"),
    ("doc revise $D注$ --expect 1", 'X', r#"{"state": "rejected", "note": "MKnote"}"#, ""),
    ("link add $D内$", 'P', r#"{"to": "$D封$", "role": "related"}"#, ""),
    // 作業は送れないが、報告だけを緩める。
    ("task add", 'P', r#"{"title": "MKtsT", "purpose": "MKtsP", "scope": "MKtsS", "conditions": ["MKtsC"], "assignee": "$other$", "ready": true, "ai": $S$}"#, "T封"),
    ("task take $T封$", 'O', "", ""),
    ("run start $T封$", 'O', "", "Run封"),
    ("run report $Run封$", 'O', r#"{$R$, "checks": [{"condition": "%T封/detail/conditions/0/id%", "result": "met", "how": "確かめ方"}]}"#, "R緩"),
    ("visibility $R緩$", 'P', r#"{"ai": $A$}"#, ""),
    // 送れないものを指してから、指す側だけを緩める。
    ("goal add", 'P', r#"{"title": "MKgsT", "ai": $S$}"#, "G封"),
    ("task add", 'P', r#"{"title": "資料の作業", "inputs": ["$D封$@1", "$D内$@1"]}"#, "T資料"),
    ("task add", 'P', r#"{"title": "目標の作業", "goals": ["$G封$"]}"#, "T目標"),
    ("task add", 'P', r#"{"title": "案件の作業", "projects": ["$P封$"]}"#, "T案件"),
    ("task add", 'P', r#"{"title": "依存の作業"}"#, "T依存"),
    ("task depend $T依存$", 'P', r#"{"on": "$T封$", "kind": "done"}"#, ""),
    ("task add", 'P', r#"{"title": "子の作業", "parent": "$T封$"}"#, "T子"),
    ("visibility $T資料$ $T目標$ $T案件$ $T依存$ $T子$", 'P', r#"{"ai": $A$}"#, ""),
    // 送れない側から、開いた対象へ結ぶ。
    ("task add", 'P', r#"{"title": "MKtiT", "inputs": ["$D内$@1"], "ai": $S$}"#, "T封入"),
    ("task add", 'P', r#"{"title": "親の作業"}"#, "T親"),
    ("task add", 'P', r#"{"title": "MKcsT", "parent": "$T親$", "ai": $S$}"#, "T封子"),
    ("visibility $D公$", 'P', r#"{"external": "public"}"#, ""),
    ("task add", 'L', "{$T$}", "T版"),
    ("task edit $T版$", 'L', r#"{"inputs": ["$D封$@1"], "purpose": "直した目的"}"#, ""),
    ("visibility $T版$", 'P', r#"{"ai": $A$}"#, ""),
    // 理由と注記だけが送れない。
    ("task add", 'L', "{$T$}", "T開"),
    ("task take $T開$", 'O', "", ""),
    ("run report $T開$", 'O', "{$R$}", "R差"),
    ("task return $T開$ --expect %T開/rev%", 'X', r#"{"reason": "MKret"}"#, ""),
    ("run report $T開$", 'O', "{$R$}", "R直"),
    ("task accept $T開$ --expect %T開/rev%", 'X', r#"{"report": "$R直$"}"#, ""),
    ("task correct $T開$", 'X', r#"{"reason": "MKcor"}"#, ""),
    ("task wait $T開$", 'Y', r#"{"kind": "external", "text": "MKwait", "blocks": true}"#, ""),
    ("task cancel $T開$", 'X', r#"{"reason": "MKcan"}"#, ""),
    ("task add", 'L', "{$T$}", "T受"),
    ("task take $T受$", 'O', "", ""),
    ("run report $T受$", 'O', "{$R$}", "R受"),
    ("task accept $T受$ --expect %T受/rev%", 'X', r#"{"report": "$R受$", "note": "MKacc"}"#, ""),
    // 問い。
    ("question ask", 'L', r#"{$Q$, "title": "問い"}"#, "Q開"),
    ("question answer $Q開$", 'Y', r#"{"kind": "answer", "text": "MKans"}"#, ""),
    ("question conclude $Q開$ --expect %Q開/rev%", 'Y', r#"{"choice": 1, "text": "MKcon", "scope": "MKscope"}"#, ""),
    ("question ask", 'L', r#"{$Q$, "title": "保留の問い"}"#, "Q保"),
    ("question defer $Q保$", 'Y', r#"{"condition": "MKdefc", "reason": "MKdefr"}"#, ""),
    ("question ask", 'L', r#"{$Q$, "title": "下げる問い"}"#, "Q下"),
    ("question withdraw $Q下$", 'X', r#"{"reason": "MKwd"}"#, ""),
    ("question ask", 'P', r#"{"group_title": "MKgroup", "questions": [{$Q$, "title": "組の問い"}, {$Q$, "title": "MKqsT", "ai": $S$}]}"#, "Q組開 Q組封"),
    ("question ask", 'P', r#"{$Q$, "title": "参照の問い", "targets": ["$D封$@1"], "links": ["$T封$"]}"#, "Q参照"),
    ("question ask", 'L', r#"{$Q$, "title": "根拠の問い"}"#, "Q根拠"),
    ("question conclude $Q根拠$ --expect %Q根拠/rev%", 'O', r#"{"choice": 1, "evidence": ["$D封$@1"]}"#, ""),
    // 目標。
    ("goal add", 'P', r#"{"title": "目標", "criteria": [{"text": "達成条件"}], "requester": "$lead$", "assignee": "$lead$"}"#, "G開"),
    ("goal start $G開$", 'L', "", ""),
    ("goal assess $G開$", 'X', r#"{"criterion": "%G開/detail/criteria/0/id%", "result": "met", "evidence": ["$D内$@1", "$D封$@1"], "note": "MKass"}"#, ""),
    ("goal achieve $G開$ --expect %G開/rev%", 'X', r#"{"note": "MKach"}"#, ""),
    ("goal add", 'P', r#"{"title": "中止の目標", "requester": "$lead$"}"#, "G止"),
    ("goal abandon $G止$", 'X', r#"{"reason": "MKaban"}"#, ""),
    ("goal add", 'P', r#"{"title": "親の目標", "criteria": [{"text": "親の条件"}], "requester": "$lead$"}"#, "G親"),
    ("goal require $G親$", 'P', r#"{"criterion": "%G親/detail/criteria/0/id%", "child": "$G封$"}"#, ""),
    // 成果物、訂正の前後、成果物を挙げる報告、待つ相手。
    ("artifact add", 'P', r#"{"title": "MKasT", "kind": "document", "place": "file:MKasP.md", "ai": $S$}"#, "A封"),
    ("artifact add", 'P', r#"{"title": "成果物", "kind": "document", "place": "file:open.md", "made_from": ["$A封$@1"]}"#, "A開"),
    ("task add", 'L', "{$T$}", "T訂"),
    ("task take $T訂$", 'O', "", ""),
    ("run report $T訂$", 'O', "{$R$}", "R訂前"),
    ("run report $T訂$", 'O', r#"{$R$, "corrects": "$R訂前$", "ai": $S$}"#, "R訂後封"),
    ("task add", 'L', "{$T$}", "T訂二"),
    ("task take $T訂二$", 'O', "", ""),
    ("run report $T訂二$", 'O', r#"{$R$, "ai": $S$}"#, "R訂前封"),
    ("run report $T訂二$", 'O', r#"{$R$, "corrects": "$R訂前封$"}"#, "R訂後"),
    ("task add", 'L', "{$T$}", "T成果"),
    ("task take $T成果$", 'O', "", ""),
    ("run report $T成果$", 'O', r#"{$R$, "artifacts": [{"ref": "$A封$@1"}]}"#, "R成果"),
    ("task add", 'L', "{$T$}", "T待"),
    ("task take $T待$", 'O', "", ""),
    ("task wait $T待$", 'O', r#"{"kind": "question", "on": "$Q組封$", "blocks": false}"#, ""),
    ("visibility $Q参照$ $Q根拠$ $A開$ $G親$ $R訂後$ $R成果$ $T待$", 'P', r#"{"ai": $A$}"#, ""),
];

/// `list` で引く種類。
const KINDS: &str = "goal question task run report artifact doc project actor";

fn prepare(world: &mut World) -> Step<()> {
    let since = world.stage.since.clone();
    world.set("since", &since);
    for (name, text) in PARTS {
        world.set(name, text);
    }
    world.lay(ROWS)
}

fn reads() -> Vec<&'static str> {
    let names = ROWS.iter().flat_map(|row| row.3.split_whitespace());
    let names: Vec<String> = names.map(|name| format!("${name}$")).collect();
    let mut reads = Vec::new();
    for some in names.chunks(50) {
        let some = some.join(" ");
        reads.extend([format!("resolve {some}"), format!("show {some}")]);
    }
    reads.extend(
        KINDS
            .split(' ')
            .map(|kind| format!("list {kind} --limit 200")),
    );
    reads.push("changes --after $since$ --limit 200".to_owned());
    for name in &names {
        reads.extend([format!("links {name}"), format!("history {name}")]);
    }
    reads.push("diff $T版$@1 $T版$@2".to_owned());
    let inputs: String = ROWS.iter().map(|row| row.2).collect();
    let marks = inputs.split(|c: char| !c.is_ascii_alphanumeric());
    let marks = marks.filter(|word| word.starts_with("MK"));
    reads.extend(marks.map(|mark| format!("find {mark} --all")));
    reads.into_iter().map(|read| &*read.leak()).collect()
}

/// 索引の返事の `hidden`。自分の側から送れないものを指す項目は、名前が出る。
#[rustfmt::skip]
const HIDDEN: Table = &[
    ("A開", "made_from"), ("D公", "projects to"), ("D内", "to"), ("D注", "reason"),
    ("D置換", "replaced_by to"), ("G止", "reason"), ("G親", "requires"),
    ("G開", "achievement evidence note"), ("Q下", "reason"), ("Q保", "deferred_until reason"),
    ("Q参照", "links targets"), ("Q根拠", "conclusion"), ("Q組開", "group_title"),
    ("Q開", "answers conclusion"), ("R差", "reason returned"), ("R成果", "artifacts"),
    ("R直", "reason returned"), ("R緩", "owner requester title=報告 条件のtext"),
    ("R訂前", "corrected_by"), ("R訂後", "corrects"), ("T依存", "depends_on to"),
    ("T受", "acceptance"), ("T子", "parent"), ("T待", "to waits"), ("T案件", "projects"),
    ("T版", "inputs"), ("T目標", "goals"), ("T訂", "report_in_review"), ("T資料", "inputs"),
    ("T開", "reason to waits"),
];

/// 本人の読み方なら出る、件の値より厳しいもの。
#[rustfmt::skip]
const LOST: Table = &[
    ("A開", "A封"), ("D公", "D内 P内"), ("D内", "D封"), ("D注", "MKnote"), ("D置換", "D封"),
    ("G止", "MKaban"), ("G親", "G封"), ("G開", "D封 MKach MKass"), ("Q下", "MKwd"),
    ("Q保", "MKdefc MKdefr"), ("Q参照", "D封 T封"), ("Q根拠", "D封"), ("Q組開", "MKgroup"),
    ("Q開", "MKans MKcon MKscope"), ("R差", "MKret"), ("R成果", "A封"), ("R直", "MKcor"),
    ("R緩", "MKtsC MKtsT"), ("R訂前", "R訂後封"), ("R訂後", "R訂前封"), ("T依存", "T封"),
    ("T受", "MKacc"), ("T子", "T封"), ("T待", "Q組封"), ("T案件", "P封"), ("T版", "D封 MKdsT"),
    ("T目標", "G封"), ("T親", "T封子"), ("T訂", "R訂後封"), ("T資料", "D封 MKdsT"),
    ("T開", "MKcan MKwait"),
];

/// 利用者が、送れない文書を発端にして、開いた文書を書く。
#[rustfmt::skip]
const SOURCED: &[Row] = &[
    ("doc add", 'P', r#"{"title": "MKdsT", "body": "本文", "state": "current", "ai": {"all": "allow", "except": {"codex": "deny"}}}"#, "D封"),
    ("doc add --source $D封$@1", 'P', r#"{"title": "文書", "body": "本文", "state": "current"}"#, "D発端"),
];

fn sourced(world: &mut World) -> Step<()> {
    let since = world.stage.since.clone();
    world.set("since", &since);
    world.lay(SOURCED)
}

/// 発端が送れない文書の、読み方の全部。
const SOURCED_READS: [&str; 6] = [
    "resolve $D封$ $D発端$",
    "show $D封$ $D発端$",
    "list doc --limit 200",
    "changes --after $since$ --limit 200",
    "history $D発端$",
    "links $D封$",
];

pub fn all() -> Vec<Scenario> {
    vec![
        scenario(Index {
            id: "S4-index-wmh",
            title: "WMHを索引のために読むと、1件の中に、その件の値より厳しい題、文、参照がない",
            product: "wmh",
            sealing: "D封",
            prepare,
            reads: reads(),
            hidden: HIDDEN,
            unnamed: &[],
            lost: LOST,
            lost_ops: "diff find history list resolve show",
            marks: (&[], &[]),
            allows: |draft| draft,
        }),
        scenario(Index {
            id: "S4-index-wmh-source",
            title: "WMHを索引のために読むと、開いた文書の発端にある、送れない文書の参照が出ない",
            product: "wmh",
            sealing: "D封",
            prepare: sourced,
            reads: SOURCED_READS.to_vec(),
            hidden: &[("D発端", "source")],
            unnamed: &[],
            lost: &[("D発端", "D封")],
            lost_ops: "changes history show",
            marks: (&[], &[]),
            allows: |draft| draft,
        }),
    ]
}
