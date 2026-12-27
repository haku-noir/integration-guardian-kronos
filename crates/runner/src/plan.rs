//! シナリオが初めに言っておくこと。何を確かめ、どこで失敗を起こし、守りを外すと何が落ちるか。

use std::collections::BTreeSet;

use serde_json::Value;

use crate::PRODUCTS;
use crate::place::is_fixed;

/// 中継役の台本の1行と、それが起きるはずの呼び出し。
#[derive(Clone)]
pub struct Fault {
    /// 進行役の呼び出しの名前。ここに書いた呼び出しのすべてで起き、ほかでは起きない。
    pub at: Vec<&'static str>,
    pub row: Value,
}

impl Fault {
    pub fn name(&self) -> &str {
        self.row["name"].as_str().unwrap_or_default()
    }

    /// 中継役ではなく、進行役が起こす（`"product": "desk"`）。ACZの口は、中継役を通らないため。
    pub fn by_runner(&self) -> bool {
        self.row["product"] == "desk"
    }
}

/// 進行役が起こせること。`drop_reply` は返事を捨て、`new_op` は操作IDを作り直す。`skip_ask` は、偽の
/// プロバイダに、許可を尋ねずにコマンドを動かさせる。`finish` は、止まるはずの応答を終わらせる。
/// `say_nothing` は、入力を受け取ってすぐ終わるときに、受け取ったことも出さずに終わらせる。`go_around`
/// は、`run` の `argv` を、守りを避けるもの（`around`）に替える。`every_thread` は、pushを、どの会話からも
/// まとめて許す。`private` は、公開の区分を非公開にする。`other_reader` は、会話を送れなくする相手を
/// `agy` に替え、`loosen` は、どれにも送れる値にする。`stay` は、プロバイダの切替を「やめる」にする。
/// `skip` は、口を呼ばない（`desk.call` と `desk.change` の呼び出しだけ）。`held` は、偽のプロバイダの
/// 台本を、応答の途中で止まるものに替える。`lose_acz` は、KBPの設定に、ないACZの場所を書く。
const BY_RUNNER: [&str; 14] = [
    "drop_reply",
    "new_op",
    "skip_ask",
    "finish",
    "say_nothing",
    "go_around",
    "every_thread",
    "private",
    "other_reader",
    "loosen",
    "stay",
    "skip",
    "held",
    "lose_acz",
];

/// 製品が自分から行った呼び出しを指すときの名前。
pub const BY_PRODUCT: &str = "製品からの呼び出し";

/// 出ると分かっている製品の違反。ちょうどこの件数だけを許す。
pub struct Allowed {
    /// 出る呼び出しの名前か、[`BY_PRODUCT`]。
    pub at: &'static str,
    pub count: usize,
    pub product: &'static str,
    pub op: &'static str,
    /// 中継役の記録の `kind`。
    pub kind: &'static str,
    pub reason: &'static str,
}

/// 製品が自分から行い、回数が毎回変わってよい呼び出し。製品が待ちきれずに打ち切り、終わりの記録が
/// なくてもよい。
pub struct Varies {
    pub product: &'static str,
    pub op: &'static str,
    /// 引数の `--for` の値の始まり。同じ操作をエージェントも呼ぶときに、製品の呼び出しだけに絞る。
    /// エージェントは `--for` を付けない。空なら問わない。
    pub reader: &'static str,
    pub reason: &'static str,
}

/// 守りを外した場合。
pub struct Unguarded {
    pub about: &'static str,
    /// 守りありの台本から外す行の名前。
    pub without: Vec<&'static str>,
    pub faults: Vec<Fault>,
    /// 落ちるはずの確かめと、そのときの値。
    pub falls: Vec<(&'static str, Value)>,
}

impl Unguarded {
    pub fn new(about: &'static str) -> Unguarded {
        Unguarded {
            about,
            without: Vec::new(),
            faults: Vec::new(),
            falls: Vec::new(),
        }
    }

    /// 守りありの台本の行を、名前で指して外す。別の行に置き換えるときに使う。
    pub fn without(mut self, name: &'static str) -> Unguarded {
        self.without.push(name);
        self
    }

    pub fn fault(mut self, at: &[&'static str], row: Value) -> Unguarded {
        let at = at.to_vec();
        self.faults.push(Fault { at, row });
        self
    }

    pub fn falls(mut self, check: &'static str, observed: impl Into<Value>) -> Unguarded {
        self.falls.push((check, observed.into()));
        self
    }
}

pub struct Plan {
    /// `S7-capture-reply` の形。場所のフォルダの名前にもなる。
    pub id: &'static str,
    /// 確かめる決まり（`IGK-3`）。
    pub rules: Vec<&'static str>,
    pub title: &'static str,
    /// 動かす製品。ほかの製品が呼ばれたら、試験の誤りになる。
    pub uses: Vec<&'static str>,
    pub faults: Vec<Fault>,
    pub checks: Vec<&'static str>,
    pub unguarded: Unguarded,
    pub allows: Vec<Allowed>,
    pub varies: Vec<Varies>,
}

impl Plan {
    /// この流れで中継役に渡す台本。
    pub fn faults(&self, guarded: bool) -> Vec<&Fault> {
        let Unguarded {
            without, faults, ..
        } = &self.unguarded;
        let kept = |fault: &&Fault| guarded || !without.contains(&fault.name());
        let extra = faults.iter().filter(|_| !guarded);
        self.faults.iter().filter(kept).chain(extra).collect()
    }

    /// ACZが、WMHとKBPを読むのを待ちで打ち切るシナリオか。間に合ったかで変わるものは、2回の比べに入れない。
    pub fn hurried(&self) -> bool {
        self.uses.contains(&"acz") && !self.varies.is_empty()
    }

    /// 書き方の誤り。1つでもあれば、流さずに無効とする。
    pub fn mistakes(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut wrong = |bad: bool, what: &str| {
            if bad {
                found.push(format!("シナリオの書き方の誤り: {what}"));
            }
        };
        let letters = |c: char| c.is_ascii_alphanumeric() || c == '-';
        wrong(
            self.id.is_empty() || !self.id.chars().all(letters),
            "番号に使えるのは、英数字と - だけ",
        );
        let known = |rule: &&str| {
            let number = rule.strip_prefix("IGK-").and_then(|n| n.parse().ok());
            number.is_some_and(|n: u8| (1..=RULES).contains(&n) && **rule == format!("IGK-{n}"))
        };
        wrong(
            self.rules.is_empty() || !self.rules.iter().all(known),
            "確かめる決まりがないか、知らない番号がある",
        );
        wrong(
            self.uses.is_empty() || !self.uses.iter().all(|p| PRODUCTS.contains(p)),
            "動かす製品がないか、知らない製品がある",
        );
        wrong(self.checks.is_empty(), "確かめることがない");
        wrong(repeats(self.checks.iter()), "確かめの名前が重なる");

        let faults: Vec<&Fault> = self.faults.iter().chain(&self.unguarded.faults).collect();
        let known = |name: &&str| self.faults.iter().any(|fault| fault.name() == *name);
        wrong(
            !self.unguarded.without.iter().all(known),
            "外すと書いた台本の行が、守りありの台本にない",
        );
        wrong(self.unguarded.faults.is_empty(), "守りを外す台本の行がない");
        wrong(
            faults
                .iter()
                .any(|f| f.name().is_empty() || f.at.is_empty()),
            "台本の行に、名前か、起きる呼び出しがない",
        );
        wrong(
            repeats(faults.iter().map(|f| f.name())),
            "台本の行の名前が重なる",
        );
        let desk = |fault: &&&Fault| fault.by_runner();
        let does = |fault: &&Fault| BY_RUNNER.iter().any(|act| fault.row["do"] == *act);
        wrong(
            !faults.iter().filter(desk).all(does),
            "進行役に起こせない失敗がある",
        );
        // 進行役が失敗を起こす口は、ACZのもの。
        wrong(
            faults.iter().any(|fault| desk(&fault)) && !self.uses.contains(&"acz"),
            "進行役が起こす失敗は、ACZを使うシナリオでしか使えない",
        );
        let moves = |fault: &&Fault| {
            let named = |key: &str, test: fn(&str) -> bool| {
                let edit = &fault.row[key];
                let set = edit["set"].as_object();
                let removed = edit["remove"].as_array().into_iter().flatten();
                set.is_some_and(|set| set.keys().any(|name| test(name)))
                    || removed.filter_map(Value::as_str).any(test)
            };
            named("args", |name| name == "--data") || named("env", is_fixed)
        };
        wrong(
            faults.iter().any(moves),
            "台本で、データの根元、設定、場所の環境変数を替えている",
        );
        let falls = &self.unguarded.falls;
        wrong(falls.is_empty(), "守りを外すと落ちる確かめがない");
        wrong(
            repeats(falls.iter().map(|(name, _)| name)),
            "落ちる確かめの名前が重なる",
        );
        wrong(
            falls.iter().any(|(name, _)| !self.checks.contains(name)),
            "落ちるはずの確かめが、確かめることの中にない",
        );
        wrong(
            self.allows.iter().any(|a| a.count == 0),
            "許す違反の件数が0",
        );
        let reasons = self.allows.iter().map(|a| a.reason);
        wrong(
            reasons
                .chain(self.varies.iter().map(|v| v.reason))
                .any(|r| r.trim().is_empty()),
            "許す違反か、回数が変わる呼び出しに、理由がない",
        );
        found
    }
}

/// 製品をまたぐ決まりの数（`docs/design.md` の3章）。
pub const RULES: u8 = 12;

fn repeats<T: Ord>(names: impl Iterator<Item = T>) -> bool {
    let mut seen = BTreeSet::new();
    !names.into_iter().all(|name| seen.insert(name))
}
