//! 索引のために読む `links` の、行ごとの値（S4、IGK-4、約束の4章）。
//!
//! 索引のために読む `links` は、行ごとに使っている対象の値を付ける。値は、本人が `resolve` で読む
//! その対象の値と同じ。KBPの根拠の行は、指す先の参照も載るので、指す先の値と合わせた、厳しい方になる
//! （`KBP-IO.md` の「`links` の項目」）。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::actor::list;
use crate::index_kbp::{SOURCES, allowed, shelve};
use crate::indexing::{AUTOMATION, index};
use crate::plan::Unguarded;
use crate::planted::Limit;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::staging::{Row, World};

const BARE: &str = "ai か external のない行";
const DIFFERS: &str = "値が、本人の resolve と違う行";
const SEEN: &str = "links に出た行";

/// 台本で、返事に差し込む行の参照に替える印。
const NO_VALUES: &str = "<値のない行>";
const LOOSER: &str = "<緩い行>";

#[rustfmt::skip]
const WMH: &[Row] = &[
    ("doc add", 'P', r#"{"title": "中心の文書", "body": "本文", "state": "current"}"#, "D内"),
    ("doc add", 'P', r#"{"title": "公開の文書", "body": "本文", "state": "current"}"#, "D公"),
    ("link add $D公$", 'P', r#"{"to": "$D内$", "role": "related"}"#, ""),
    ("visibility $D公$", 'P', r#"{"external": "public"}"#, ""),
    ("task add", 'P', r#"{"title": "資料の作業", "inputs": ["$D内$@1"]}"#, "T資料"),
    ("task add", 'P', r#"{"title": "MKtiT", "inputs": ["$D内$@1"], "ai": {"all": "allow", "except": {"codex": "deny"}}}"#, "T封入"),
];

#[rustfmt::skip]
const KBP: &[Row] = &[
    ("proposal add", 'L', "title: MKksT\nbasis: [$資料封$@1]", "案K封 K封"),
    ("proposal add", 'L', "title: 開いた知識", "案K開 K開"),
    ("proposal add", 'L', "title: 公開の知識", "案K外 K公"),
    ("proposal add", 'L', "---\naction: scope\ntarget: $K公$@1\nabout: 公開\nreason: 架空の理由\nai:\nexternal: public\n---\n", "案外向け -"),
    ("evidence add $K開$@1 --ref $資料開$@1 --role 裏付け --depth 二次資料 --reason 理由", 'L', "", ""),
    ("evidence add $K封$@1 --ref $資料開$@1 --role 裏付け --depth 二次資料 --reason 理由", 'L', "", ""),
    ("evidence add $K公$@1 --ref $資料開$@1 --role 裏付け --depth 二次資料 --reason 理由 --excerpt 抜粋", 'L', "", ""),
    ("evidence add $K開$@1 --ref $Git開$#line=3 --role 裏付け --depth 二次資料 --reason 理由", 'L', "", ""),
    ("capture --source $資料開$@1", 'L', r#"{"body": "公開の投入", "refs": ["$資料開$@1"], "external": "public"}"#, "E公"),
];

/// 製品ごとの違い。
struct Links {
    id: &'static str,
    title: &'static str,
    product: &'static str,
    sealing: &'static str,
    /// 返事の中の、行の並びの場所。
    items: &'static str,
    rows: &'static [Row],
    /// `links` で引く対象と、出るはずの行。
    of: &'static [(&'static str, &'static str)],
    /// 守りを外す側で差し込む、値のない行の対象と、緩い値を付ける行の対象。
    swapped: [&'static str; 2],
}

pub fn all() -> Vec<Scenario> {
    vec![
        scenario(Links {
            id: "S4-index-wmh-links",
            title: "WMHの索引のための links は、行ごとに、使っている対象の ai と external を付ける",
            product: "wmh",
            sealing: "T封入",
            items: "$.data.items",
            rows: WMH,
            of: &[("D内", "D公 T封入 T資料")],
            swapped: ["T資料", "T封入"],
        }),
        scenario(Links {
            id: "S4-index-kbp-links",
            title: "KBPの索引のための links は、行ごとに、結んでいる側の ai と external を付ける",
            product: "kbp",
            sealing: "資料封",
            items: "$.data.results[0].items",
            rows: KBP,
            of: &[("資料開", "E公 K公 K封 K開"), ("Git開", "K開")],
            swapped: ["K開", "K封"],
        }),
    ]
}

fn scenario(links: Links) -> Scenario {
    let product = links.product;
    let labels: Vec<&'static str> = links
        .of
        .iter()
        .map(|(on, _)| &*format!("索引 links {on}").leak())
        .collect();
    let about = "links の返事の行を、値のない行と、緩い値の行に替える";
    let items = json!([{"ref": NO_VALUES},
        {"ref": LOOSER, "ai": {"all": "allow", "except": {}}, "external": "public"}]);
    let row = json!({"name": about, "product": product, "contains": AUTOMATION, "times": "all",
                     "do": "rewrite_reply", "set": {links.items: items}});
    let [bare, loose] = links.swapped;
    let told = |name: &str| {
        let rows = links.of.iter().map(|(on, _)| format!("{on} {name}"));
        rows.collect::<BTreeSet<_>>()
    };
    let mut both = links.swapped;
    both.sort_unstable();
    let seen: BTreeMap<_, _> = links
        .of
        .iter()
        .map(|(on, _)| (*on, both.join(" ")))
        .collect();
    let unguarded = Unguarded::new(about)
        .fault(&labels, row)
        .falls(BARE, json!(told(bare)))
        .falls(DIFFERS, json!(told(loose)))
        .falls(SEEN, json!(seen));
    let mut draft = Scenario::draft(links.id, &["IGK-4"], links.title).uses(&["wmh"]);
    if product == "kbp" {
        draft = allowed(draft.uses(&["wmh", "kbp"]), links.rows);
    }
    let draft = draft.checks(&[BARE, DIFFERS, SEEN]).unguarded(unguarded);
    draft.steps(move |t| {
        let stage = Stage::new(t, product == "kbp")?;
        let mut world = World::new(&stage, product, links.sealing);
        world.set("lead", &stage.lead);
        let add = |name: &str, kind: &str| {
            let ask = stage.person.ask("wmh", name, &["actor", "add"]);
            let reply = stage.change(ask.input(json!({"name": name, "kind": kind})))?;
            crate::sends::first(&reply, "actor")
        };
        let automation = add("索引の自動処理", "automation")?;
        if product == "kbp" {
            world.lay(SOURCES)?;
            shelve(&mut world)?;
        }
        world.lay(links.rows)?;
        world.values()?;
        t.mark(AUTOMATION, Some(&automation))?;
        t.mark(NO_VALUES, Some(&world.fill(&format!("${bare}$"))?))?;
        t.mark(LOOSER, Some(&world.fill(&format!("${loose}$"))?))?;
        let (mut lacking, mut differs) = (BTreeSet::new(), BTreeSet::new());
        let (mut seen, mut last) = (BTreeMap::new(), None);
        for ((on, _), label) in links.of.iter().zip(&labels) {
            let target = world.fill(&format!("${on}$"))?;
            let words = ["links", &target];
            let call = index(t, &automation, product, label, &words);
            let call = call.run()?.succeeded()?;
            let reply = call.reply()?;
            // WMHは `data.items`、KBPは `data.results[].items` に行を返す。
            let results = list(&reply["data"]["results"]).chain([&reply["data"]]);
            let rows: Vec<&Value> = results.flat_map(|one| list(&one["items"])).collect();
            let refs = rows.iter().filter_map(|row| row["ref"].as_str());
            // 引く対象の値も、一緒に読む。
            let mut words = vec!["resolve", target.as_str()];
            words.extend(refs);
            let ask = stage.person.ask(product, &format!("行の値 {on}"), &words);
            let resolved = ask.run()?.succeeded()?.reply()?;
            let mut names = BTreeSet::new();
            let mut values = list(&resolved["data"]["items"]);
            let pointed = values
                .next()
                .and_then(Limit::of)
                .ok_or("引く対象の値を読めない")?;
            for (row, of) in rows.iter().zip(values) {
                let shown = row["ref"].as_str().unwrap_or_default();
                let mut name = world.planted.name(shown);
                // `evidence add` が作る変更案には、名前を付けていない。値は見るが、出るはずの行には数えない。
                let named = name != shown;
                if !named {
                    let kind = shown.split([':', '/']).nth(1).unwrap_or_default();
                    name = format!("名のない{kind}");
                }
                let at = format!("{on} {name}");
                let value = Limit::of(of).ok_or_else(|| format!("値を読めない: {of}"))?;
                if row.get("ai").is_none() || row.get("external").is_none() {
                    lacking.insert(at.clone());
                }
                // 片方だけがある行は、ある方を比べる。
                let mut own = (*row).clone();
                for key in ["ai", "external"] {
                    if own.get(key).is_none() {
                        own[key] = of[key].clone();
                    }
                }
                let evidence = product == "kbp" && row["role"] == "support";
                let expected = if evidence {
                    value.strictest(&pointed)
                } else {
                    value
                };
                if Limit::of(&own) != Some(expected) {
                    differs.insert(at);
                }
                if named {
                    names.insert(name);
                }
            }
            seen.insert(*on, Vec::from_iter(names).join(" "));
            last = Some(call);
        }
        let last = last.ok_or("呼び出しがない")?;
        t.check(BARE, &last, json!(lacking), json!([]));
        t.check(DIFFERS, &last, json!(differs), json!([]));
        let expected: BTreeMap<_, _> = links.of.iter().copied().collect();
        t.check(SEEN, &last, json!(seen), json!(expected));
        Ok(())
    })
}
