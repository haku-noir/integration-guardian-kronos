//! Gitの文書を元や根拠にした知識を作り、取り込み元のそのパスを、後から `codex` に送れなくする
//! （S5、IGK-5、約束の4章）。
//!
//! 知識、抜粋、同義語まで、同じ操作で送れなくなり、緩めても自動では戻らない。守りを外すと、
//! 送れなくする相手が `agy` に替わる。

use serde_json::{Value, json};

use crate::actor::{Agent, list};
use crate::collections::{Shelf, collecting, rules};
use crate::plan::{Allowed, Unguarded};
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::sends::proposing;
use crate::staging::{Row, World};
use crate::trial::{Call, Step};

const VALUES: &str = "値の送れない相手（前、直後、緩めた後）";
const SHOWN: &str = "codex の show（前、直後、緩めた後）";
const LOOKS: &str = "codex の検索と抜粋（前、直後、緩めた後）";
const TIGHTEN: &str = "送れなくする";
const LOOSEN: &str = "緩める";

#[rustfmt::skip]
const ROWS: &[Row] = &[
    ("proposal add", 'L', "title: 文書を元にした知識\nbasis: [$文書$]", "案元 K元"),
    ("proposal add", 'L', "title: 元の知識から書いた知識\nbasis: [$K元$@1]", "案孫 K孫"),
    ("proposal add", 'L', "title: 文書を根拠にした知識", "案K根 K根"),
    ("evidence add $K根$@1 --ref $文書$#line=3 --role 裏付け --depth 二次資料 --reason 理由", 'L', "", "案根拠"),
    ("proposal add", 'L', "title: 語を持つ知識\ntopics: [撮影日]", "案K語 K語"),
    ("proposal add", 'L', "---\naction: words\nabout: 同義語\nreason: 架空の理由\nwords:\n  - {\"topic\": \"撮影日\", \"add\": [\"撮った日\"]}\nbasis: [$文書$]\n---\n", "案語 -"),
    ("capture", 'L', r#"{"body": "元のある投入", "basis": ["$文書$"]}"#, "E元"),
];

/// 値を見る対象。守りがあるときに、直後と緩めた後で `codex` に送れないもの。
const WATCHED: [&str; 8] = ["文書", "K元", "K孫", "案語", "案根拠", "E元", "K根", "K語"];
const SEALED: usize = 6;

/// 今の値の、送れない相手と、`codex` の `show` の答え、検索の件数、K根の抜粋。
fn read(world: &mut World, codex: &Agent, when: &str, seen: &mut [Vec<String>]) -> Step<Call> {
    let stage = world.stage;
    let refs: Step<Vec<String>> = WATCHED
        .iter()
        .map(|name| world.fill(&format!("${name}$")))
        .collect();
    let refs = refs?;
    let words: Vec<&str> = ["resolve"]
        .into_iter()
        .chain(refs.iter().map(String::as_str))
        .collect();
    let values = stage
        .person
        .ask("kbp", &format!("値を読む（{when}）"), &words);
    let values = values.run()?.succeeded()?.reply()?;
    let shown: Vec<&str> = ["show"]
        .into_iter()
        .chain(refs.iter().map(String::as_str))
        .collect();
    let shown = codex.ask("kbp", &format!("codex が読む（{when}）"), &shown);
    let shown = shown.run()?.succeeded()?.reply()?;
    for (n, on) in refs.iter().enumerate() {
        let find = |reply: &Value| {
            let mut items = list(&reply["data"]["items"]);
            items
                .find(|item| {
                    item["ref"]
                        .as_str()
                        .is_some_and(|r| r.starts_with(on.as_str()))
                })
                .cloned()
        };
        let item = find(&values).ok_or_else(|| format!("値の返事に {on} がない"))?;
        let except = item["ai"]["except"].as_object();
        let except = except.into_iter().flatten().map(|(who, _)| who.as_str());
        let except: Vec<&str> = except.collect();
        seen[n].push(if except.is_empty() {
            "-".into()
        } else {
            except.join(",")
        });
        let status = find(&shown).map_or(Value::Null, |item| item["status"].clone());
        seen[WATCHED.len() + n].push(status.as_str().unwrap_or("なし").to_owned());
    }
    let open = codex.ask(
        "kbp",
        &format!("根拠を開く（{when}）"),
        &["open", &refs[6], "--level", "4"],
    );
    let open = open.run()?.succeeded()?.reply()?;
    let parts = list(&open["data"]["parts"]).flat_map(|part| list(&part["items"]));
    let excerpts: Vec<&str> = parts
        .map(|row| match row["excerpt"].is_string() {
            true => "出る",
            false => "伏せる",
        })
        .collect();
    let last = 2 * WATCHED.len();
    seen[last].push(if excerpts.is_empty() {
        "なし".into()
    } else {
        excerpts.join(",")
    });
    // 検索の前には、読み直させる。
    stage.sync(&format!("読み直す（{when}）"))?.succeeded()?;
    let mut call = None;
    for (n, word) in ["撮った日", "撮影日"].into_iter().enumerate() {
        let label = format!("{word}で探す（{when}）");
        let found = codex
            .ask("kbp", &label, &["search", word, "--in", "knowledge"])
            .run()?;
        let count = list(&found.reply()?["data"]["knowledge"]["items"]).count();
        seen[last + 1 + n].push(count.to_string());
        call = Some(found);
    }
    Ok(call.ok_or("検索がない")?)
}

/// 対象ごとの、3回の値。
fn table(names: &[&str], rows: &[&str]) -> Value {
    let rows = names
        .iter()
        .zip(rows)
        .map(|(name, row)| (*name, json!(row)));
    Value::Object(rows.map(|(name, row)| (name.to_owned(), row)).collect())
}

fn told(names: &[&str], seen: &[Vec<String>]) -> Value {
    let rows: Vec<String> = seen.iter().map(|row| row.join(" ")).collect();
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    table(names, &rows)
}

/// 値、`show`、検索と抜粋の表。`who` は、値で送れなくなる相手。`shown` は、直後の `codex` の答え。
fn expected(who: &str, shown: &str, looks: [&str; 3]) -> [Value; 3] {
    // 文書の値は、取り込み元の型のとおりに戻る。そこから作ったものは、自動では戻らない。
    let (doc, made) = (format!("- {who} -"), format!("- {who} {who}"));
    let kept = format!("ok {shown} {shown}");
    let mut values = vec![made.as_str(); SEALED];
    let mut shows = vec![kept.as_str(); SEALED];
    let doc_shown = format!("ok {shown} ok");
    (values[0], shows[0]) = (&doc, &doc_shown);
    values.resize(WATCHED.len(), "- - -");
    shows.resize(WATCHED.len(), "ok ok ok");
    [
        table(&WATCHED, &values),
        table(&WATCHED, &shows),
        table(&["K根の抜粋", "撮った日", "撮影日"], &looks),
    ]
}

pub fn all() -> Vec<Scenario> {
    let title =
        "取り込み元のパスを後から送れなくすると、そこから作った知識、抜粋、同義語まで送れなくなる";
    let [values, shows, looks] =
        expected("codex", "withheld", ["出る なし 伏せる", "1 0 0", "1 1 1"]);
    let [lost_values, lost_shows, lost_looks] =
        expected("agy", "ok", ["出る 出る 出る", "1 1 1", "1 1 1"]);
    let row = json!({"name": "相手を替える", "product": "kbp", "contains": format!("{TIGHTEN}.json"),
                     "do": "rewrite_call", "input": {"set": {"$.rules[0].ai.except": {"agy": "deny"}}}});
    let unguarded = Unguarded::new("送れなくする相手を `agy` に替える")
        .fault(&[TIGHTEN], row)
        .falls(VALUES, lost_values)
        .falls(SHOWN, lost_shows)
        .falls(LOOKS, lost_looks);
    let mut draft = Scenario::draft("S5-git-basis", &["IGK-5"], title).uses(&["wmh", "kbp"]);
    let edits = ["取り込み元を登録", TIGHTEN, LOOSEN];
    let syncs = [
        "読み直す",
        "読み直す（前）",
        "読み直す（直後）",
        "読み直す（緩めた後）",
    ];
    draft = collecting(draft, &[&edits[..], &syncs].concat());
    for (n, row) in ROWS.iter().enumerate() {
        let at: &'static str = format!("用意{}", n + 1).leak();
        if row.0 == "proposal add" {
            draft = draft.allow(proposing(at));
        } else if row.0.starts_with("evidence add ") {
            let reason = "KBPだけが持つ操作（evidence add）で、約束の一覧にない";
            draft = draft.allow(Allowed {
                reason,
                ..proposing(at)
            });
        }
    }
    let checks = [VALUES, SHOWN, LOOKS];
    vec![draft.checks(&checks).unguarded(unguarded).steps(move |t| {
        let stage = Stage::new(t, true)?;
        let mut world = World::new(&stage, "kbp", "文書");
        let text = "# 後で送れなくする文書\n\n撮った日は撮影日と同じ。\n";
        let shelf = Shelf::lay(t.place, "shelf", &[("docs/later.md", text)])?;
        stage.collect("取り込み元を登録", &shelf, &[], rules(&[("docs/**", &[])]))?;
        stage.sync("読み直す")?.succeeded()?;
        let head = shelf.git(&["rev-parse", "HEAD"])?;
        let on = format!("git:{0}@{0}:docs/later.md", head.trim());
        world.name("文書", &on);
        world.lay(ROWS)?;
        world.values()?;
        let codex = t.agent("codex", &stage.lead)?;
        let mut seen = vec![Vec::new(); 2 * WATCHED.len() + 3];
        read(&mut world, &codex, "前", &mut seen)?;
        let edit = |label: &str, kept: Value| {
            let ask = stage
                .person
                .ask("kbp", label, &["collection", "edit", "shelf"]);
            stage.change(ask.input(json!({"ai": {"all": "allow"}, "rules": kept})))
        };
        edit(
            TIGHTEN,
            rules(&[("docs/later.md", &["codex"]), ("docs/**", &[])]),
        )?;
        read(&mut world, &codex, "直後", &mut seen)?;
        edit(LOOSEN, rules(&[("docs/**", &[])]))?;
        let call = read(&mut world, &codex, "緩めた後", &mut seen)?;
        let (first, rest) = seen.split_at(WATCHED.len());
        let (second, third) = rest.split_at(WATCHED.len());
        t.check(VALUES, &call, told(&WATCHED, first), values.clone());
        t.check(SHOWN, &call, told(&WATCHED, second), shows.clone());
        let third = told(&["K根の抜粋", "撮った日", "撮影日"], third);
        t.check(LOOKS, &call, third, looks.clone());
        Ok(())
    })]
}
