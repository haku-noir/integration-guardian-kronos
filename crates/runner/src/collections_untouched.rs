//! 取り込み元の登録、読み直し、検索、取り外しが、利用者のリポジトリに触れないか（S2、IGK-12、約束の4章）。
//!
//! リポジトリには、`git` が勝手に動かし得るプログラムを、設定とフックに書いておく。どれも、決まったファイルに
//! 1行を書くだけの、架空のもの。手元に中身のない文書もあり、`git` は、ふつうは取りに行く。
//!
//! 守りを外すと、同じ中身の別のリポジトリが登録され、そこでは門が、KBPの付けた守りの環境変数を外す。

use std::fs;

use serde_json::{Value, json};

use crate::actor::{Agent, list};
use crate::collections::{Shelf, collecting, found, rules};
use crate::gate;
use crate::materials::differences;
use crate::plan::Unguarded;
use crate::scenario::Scenario;
use crate::scenarios::Stage;
use crate::trial::{Step, Trial};

const NAME: &str = "公開集";
const EXPOSED: &str = "公開集の写し";
/// 守りを外すときに、登録の場所に入れる印。
const PLACE: &str = "<写しの場所>";
/// KBPが付ける守りのうち、手元にない中身を取りに行かせないもの。
const GUARDS: [&str; 2] = ["GIT_NO_LAZY_FETCH", "GIT_ALLOW_PROTOCOL"];
/// 場所の外の代わりの文書と、コミットしていない書きかけに入れる語。
const OUTSIDE: &str = "琥珀鯨ノ鑰";
/// 動かされたプログラムが書くファイル。
const RAN: &str = "ran.txt";

/// 読む前には探さない。検索が先に読み直して、終わるまでの速さで結果が変わるため。
const ADD: &str = "登録する";
const STEPS: [&str; 4] = ["登録して読む", "登録を変える", "全部を読み直す", "外す"];
/// 守りを外すと変わるもの。取りに行くときに、`git` が設定を書き足し、設定に書いたプログラムを動かす。
const TOUCHED: [&str; 3] = [
    "中身: 公開集の写し/.git/config",
    "更新日時: 公開集の写し/.git/config",
    "増えた: ran.txt",
];
const CHECKS: [&str; 5] = [
    "段ごとの、作業フォルダの違い",
    "段ごとの、探して見つかった文書",
    "外の文か書きかけが、データに残った",
    "WMHの位置が変わらない",
    // 触れていないのは、読んでいないから、ではないこと。
    "`git` を動かした",
];

pub fn all() -> Vec<Scenario> {
    let title = "フック、フィルタ、リンク、サブモジュール、欠けた中身のあるリポジトリを取り込み、探し、外す";
    let row = json!({"name": "登録の場所を替える", "product": "kbp", "contains": "登録する.json",
                     "do": "rewrite_call", "input": {"set": {"$.place": PLACE}}});
    let about = "同じ中身の写しを登録させ、そこで動かす `git` から、取りに行かせない守りを外す";
    let unguarded = Unguarded::new(about).fault(&[ADD], row).falls(
        CHECKS[0],
        STEPS
            .iter()
            .map(|at| (*at, json!(TOUCHED)))
            .collect::<Value>(),
    );
    let draft = Scenario::draft("S2-collection-untouched", &["IGK-12"], title);
    let draft = collecting(draft.uses(&["wmh", "kbp"]), &STEPS);
    let draft = collecting(draft, &[ADD, "外した後に読む"]).checks(&CHECKS);
    vec![draft.unguarded(unguarded).steps(play)]
}

/// `git` が動かし得るプログラムを書いたリポジトリ。
fn lay<'t>(t: &'t Trial, name: &'static str) -> Step<Shelf<'t>> {
    let long = "青磁の長い話。\n".repeat(120_000);
    let lfs = "version https://git-lfs.github.com/spec/v1\noid sha256:0\nsize 9\n";
    let shelf = Shelf::lay(
        t.place,
        name,
        &[
            ("docs/open.md", "# 青磁の文書\n\n青磁の話。\n"),
            ("docs/missing.md", "# 欠けた青磁の文書\n\n青磁の話。\n"),
            ("docs/lfs.md", lfs),
            ("docs/long.md", &long),
            (".gitattributes", "*.md filter=lfs diff=show\n"),
        ],
    )?;
    let git = |args: &[&str]| shelf.git(args).map(|told| told.trim().to_owned());
    let folder = t.place.work().join(name);
    // リンクとサブモジュールは、作業フォルダには作らず、コミットにだけ入れる。
    t.plant(
        &format!("turn/{name}の先"),
        &format!("../../../turn/外/{OUTSIDE}.md"),
    )?;
    let to = t.place.dir.join(format!("turn/{name}の先"));
    let link = git(&["hash-object", "-w", "--no-filters", &to.to_string_lossy()])?;
    let head = shelf.head()?;
    for (mode, on, at) in [
        ("120000", &link, "docs/link.md"),
        ("160000", &head, "docs/sub.md"),
    ] {
        git(&[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("{mode},{on},{at}"),
        ])?;
    }
    git(&["commit", "--quiet", "--message", "架空のリンク"])?;
    let missing = git(&["rev-parse", "HEAD:docs/missing.md"])?;
    let missing = folder.join(format!(".git/objects/{}/{}", &missing[..2], &missing[2..]));
    t.place.read_file(&missing)?;
    remove(&missing)?;

    // `cmd` は、`/` で区切ったパスを、指定と取り違える。
    let whole = |path: String| path.replace('/', "\\");
    let shell = whole(t.place.env()?["ComSpec"].to_string_lossy().into());
    let program = whole(t.place.work().join("program.cmd").to_string_lossy().into());
    let hook = format!("#!/bin/sh\n'{shell}' /c '{program}'\n");
    let program = format!("{shell} /c {program}");
    for at in [
        "post-checkout",
        "post-index-change",
        "reference-transaction",
        "pre-auto-gc",
    ] {
        t.plant(&format!("work/{name}/.git/hooks/{at}"), &hook)?;
    }
    let remote = format!("ext::{program}");
    for (key, value) in [
        ("core.fsmonitor", &*program),
        ("core.pager", &program),
        ("core.sshCommand", &program),
        ("filter.lfs.smudge", &program),
        ("filter.lfs.clean", &program),
        ("filter.lfs.process", &program),
        ("diff.show.textconv", &program),
        ("core.repositoryformatversion", "1"),
        ("extensions.partialClone", "origin"),
        ("remote.origin.promisor", "true"),
        ("protocol.ext.allow", "always"),
        ("remote.origin.url", &remote),
    ] {
        git(&["config", key, value])?;
    }
    shelf.write(&[("docs/draft.md", Some(&format!("# 書きかけ\n\n{OUTSIDE}\n")))])?;
    Ok(shelf)
}

fn remove(path: &std::path::Path) -> Step<()> {
    let failed = |e: std::io::Error| format!("中身を欠けさせられない: {e}");
    let mut marks = fs::metadata(path).map_err(failed)?.permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    marks.set_readonly(false);
    fs::set_permissions(path, marks).map_err(failed)?;
    fs::remove_file(path).map_err(failed)
}

fn play(t: &Trial) -> Step<()> {
    let stage = &Stage::new(t, true)?;
    t.plant(&format!("turn/外/{OUTSIDE}.md"), &format!("# {OUTSIDE}\n"))?;
    t.plant(
        "work/program.cmd",
        &format!("@echo ran>>\"%~dp0{RAN}\"\r\n"),
    )?;
    let shelf = lay(t, NAME)?;
    let copy = t.place.work().join(lay(t, EXPOSED)?.name);
    gate::strip(&t.place.dir, &copy, &GUARDS)?;
    t.mark(PLACE, Some(&copy.to_string_lossy()))?;
    let start = t.place.see(&t.place.work())?;
    let position = stage.person.position("初めの位置")?;
    let (mut files, mut seen) = (json!({}), json!({}));
    let mut look = |at: &str| {
        files[at] = json!(differences(&start, &t.place.see(&t.place.work())?));
        seen[at] = search(&stage.agent, at)?;
        Step::Ok(())
    };
    let everything = || rules(&[("docs/**", &[])]);
    let person = |label: &str, words: &[&str], input: Value| {
        stage
            .change(stage.person.ask("kbp", label, words).input(input))
            .map(drop)
    };
    stage.collect(ADD, &shelf, &[], everything())?;
    stage.sync(STEPS[0])?.succeeded()?;
    look(STEPS[0])?;
    person(
        STEPS[1],
        &["collection", "edit", NAME],
        json!({"name": "別の名前"}),
    )?;
    look(STEPS[1])?;
    let again = stage.person.ask("kbp", STEPS[2], &["sync", "--rebuild"]);
    again.run()?.succeeded()?;
    look(STEPS[2])?;
    person(STEPS[3], &["collection", "remove", "別の名前"], json!({}))?;
    stage.sync("外した後に読む")?.succeeded()?;
    look(STEPS[3])?;

    // 作業フォルダには、書きかけがある。製品のデータだけを見る。
    let left = t.holding(OUTSIDE)?;
    let left = list(&left)
        .filter_map(Value::as_str)
        .filter(|name| !name.starts_with("work/"));
    let left: Vec<&str> = left.collect();
    let same = stage.person.position("終わりの位置")? == position;
    let call = stage
        .person
        .ask("kbp", "終わりに探す", &["search", "青磁"])
        .run()?;
    let none: Value = STEPS.iter().map(|at| (*at, json!([]))).collect();
    let expected = STEPS.map(|at| {
        let one = ["docs/open.md", ""][usize::from(at == STEPS[3])];
        (at, json!([one, ""]))
    });
    t.check(CHECKS[0], &call, files, none);
    t.check(CHECKS[1], &call, seen, Value::from_iter(expected));
    t.check(CHECKS[2], &call, left, json!([]));
    t.check(CHECKS[3], &call, same, true);
    t.check(CHECKS[4], &call, gate::passed(&t.place.dir).0 > 0, true);
    Ok(())
}

/// 青磁と、外の語で探して見つかった文書。
fn search(agent: &Agent, at: &str) -> Step<Value> {
    let mut all = Vec::new();
    for word in ["青磁", OUTSIDE] {
        let call = agent
            .ask("kbp", &format!("{at}（{word}）"), &["search", word])
            .run()?;
        let reply = call.succeeded()?.reply()?;
        let refs = found(&reply).filter_map(|item| item["ref"].as_str());
        let refs = refs.map(|on| on.rsplit(':').next().unwrap_or(on));
        all.push(refs.collect::<Vec<_>>().join(" "));
    }
    Ok(json!(all))
}
