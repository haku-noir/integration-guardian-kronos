//! 結果を、機械が読むJSONと、人が読む表にする。

use std::collections::BTreeMap;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use serde_json::{Value, json};

use crate::PRODUCTS;
use crate::marks::Marked;
use crate::plan::{Plan, RULES};
use crate::settings::Settings;
use crate::verdict::{Check, Judged, Outcome};

/// 1回の流れの結果。
pub struct Flow {
    pub guarded: bool,
    pub order: Vec<usize>,
    /// 何回目か。
    pub repeat: usize,
    pub judged: Judged,
    pub checks: Vec<Check>,
    pub marks: Vec<Marked>,
    /// `git` の門を通った回数。
    pub git: usize,
    /// 残した場所。
    pub place: Option<PathBuf>,
}

/// 1つのシナリオの結果。
pub struct Told<'p> {
    pub plan: &'p Plan,
    pub judged: Judged,
    pub flows: Vec<Flow>,
}

pub struct Report {
    pub outcome: Outcome,
    /// 使った製品に、代役がある。
    pub stand_in: bool,
    /// 結果のJSON。
    pub body: Value,
    stand_ins: Vec<&'static str>,
}

fn now() -> String {
    humantime::format_rfc3339_millis(SystemTime::now()).to_string()
}

impl Report {
    pub fn new(settings: &Settings, id: &str) -> Report {
        let bundle = fs::read(settings.contracts.join("bundle.json")).ok();
        let mut bundle = bundle.and_then(|text| serde_json::from_slice::<Value>(&text).ok());
        let git = |args: &[&str]| -> Option<String> {
            let mut command = Command::new("git");
            command.arg("-C").arg(&settings.contracts).args(args);
            let output = command.output().ok().filter(|o| o.status.success())?;
            Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
        };
        // 約束は、進行役とは別の所から渡されることがある。
        if let Some(bundle) = &mut bundle {
            bundle["commit"] = json!(git(&["rev-parse", "HEAD"]));
            let changes = git(&["status", "--porcelain", "--", "."]);
            bundle["changed"] = json!(changes.map(|text| !text.is_empty()));
        }
        let built = |text: &'static str| Some(text).filter(|text| !text.is_empty());
        let products: BTreeMap<&str, Value> = settings
            .products
            .iter()
            .map(|(name, p)| {
                let sums = json!({"stand_in": p.stand_in, "commit": p.commit, "exe_sha256": p.exe_sha256,
                                  "sha256": p.sha256, "version": null});
                (*name, sums)
            })
            .collect();
        let rules = (1..=RULES).map(|n| {
            json!({"rule": format!("IGK-{n}"), "outcome": null, "stand_in": false, "scenarios": []})
        });
        let stand_ins = settings.products.iter().filter(|(_, p)| p.stand_in);
        Report {
            outcome: Outcome::Pass,
            stand_in: false,
            stand_ins: stand_ins.map(|(name, _)| *name).collect(),
            body: json!({
                "outcome": Outcome::Pass,
                "stand_in": false,
                "run": id,
                "started_at": now(),
                "ended_at": null,
                "os": format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
                "contracts": bundle,
                "igk": {
                    "commit": built(env!("IGK_COMMIT")),
                    // 進行役のソースに、コミットしていない変更がある。
                    "changed": built(env!("IGK_CHANGED")).map(|text| text == "true"),
                },
                "relay_sha256": settings.relay_sha256,
                "products": products,
                "reasons": [],
                "rules": rules.collect::<Vec<_>>(),
                "scenarios": [],
                "warnings": [],
            }),
        }
    }

    /// シナリオを流さずに終わる。
    pub fn stop(&mut self, outcome: Outcome, reasons: Vec<String>) {
        self.worsen(outcome);
        self.body["reasons"] = json!(reasons);
    }

    pub fn versions(&mut self, versions: BTreeMap<String, Value>) {
        for (name, version) in versions {
            self.body["products"][name]["version"] = version;
        }
    }

    pub fn warn(&mut self, message: Option<String>) {
        push(&mut self.body["warnings"], message);
    }

    fn worsen(&mut self, outcome: Outcome) {
        self.outcome = self.outcome.max(outcome);
        self.body["outcome"] = json!(self.outcome);
        self.body["ended_at"] = json!(now());
    }

    pub fn add(&mut self, told: Told) {
        let Told {
            plan,
            judged,
            flows,
        } = told;
        let stand_in = plan.uses.iter().any(|p| self.stand_ins.contains(p));
        self.stand_in |= stand_in;
        self.body["stand_in"] = json!(self.stand_in);
        self.worsen(judged.outcome);
        for rule in self.body["rules"].as_array_mut().into_iter().flatten() {
            if !plan.rules.iter().any(|r| rule["rule"] == *r) {
                continue;
            }
            let before = [Outcome::Pass, Outcome::Invalid, Outcome::Fail]
                .into_iter()
                .find(|o| rule["outcome"] == json!(o));
            rule["outcome"] = json!(before.max(Some(judged.outcome)));
            rule["stand_in"] = json!(stand_in || rule["stand_in"] == true);
            push(&mut rule["scenarios"], Some(plan.id));
        }
        let flows = flows.into_iter().map(|flow| {
            json!({
                "guarded": flow.guarded,
                "order": flow.order,
                "repeat": flow.repeat,
                "outcome": flow.judged.outcome,
                "reasons": flow.judged.reasons,
                "checks": flow.checks,
                "marks": flow.marks,
                "git": flow.git,
                "place": flow.place,
            })
        });
        let row = json!({
            "id": plan.id,
            "title": plan.title,
            "rules": plan.rules,
            "unguarded": plan.unguarded.about,
            "stand_in": stand_in,
            "outcome": judged.outcome,
            "reasons": judged.reasons,
            "flows": flows.collect::<Vec<_>>(),
        });
        push(&mut self.body["scenarios"], Some(row));
    }

    /// 進行役の終了コード。代役での合格を、自動の処理が本物の合格と取り違えないように分ける。
    pub fn exit(&self) -> i32 {
        match self.outcome {
            Outcome::Pass if self.stand_in => 3,
            Outcome::Pass => 0,
            Outcome::Fail => 1,
            Outcome::Invalid => 2,
        }
    }

    /// 合格した組み合わせの記録。残せないときは、その理由。
    ///
    /// `whole` は、一覧のすべてのシナリオを流したか。
    pub fn passed(&self, whole: bool) -> Result<Value, &'static str> {
        let body = &self.body;
        let every = |test: &dyn Fn(&Value) -> bool| {
            PRODUCTS.iter().all(|name| test(&body["products"][name]))
        };
        let missing = [
            (self.outcome != Outcome::Pass, "合格していない"),
            (!whole, "一部のシナリオだけを流した"),
            (
                !every(&|p| p["stand_in"] == false && p["version"].is_object()),
                "3製品のすべてを、本物で動かしていない",
            ),
            (
                !every(&|p| p["version"]["contract"].is_string()),
                "約束の版が分からない製品がある",
            ),
            (
                body["rules"]
                    .as_array()
                    .is_none_or(|rules| rules.iter().any(|r| r["outcome"] != "pass")),
                "確かめていない決まりがある",
            ),
            (
                body["igk"]["commit"].is_null() || body["contracts"].is_null(),
                "IGKのコミットか、約束の番号が分からない",
            ),
        ];
        if let Some((_, why)) = missing.into_iter().find(|(bad, _)| *bad) {
            return Err(why);
        }
        let keys = [
            "products",
            "contracts",
            "igk",
            "relay_sha256",
            "os",
            "ended_at",
        ];
        Ok(keys
            .into_iter()
            .map(|key| (key.to_owned(), body[key].clone()))
            .collect())
    }

    /// 結果をフォルダに書く。書き終えてから名前を付けるので、途中のものは残らない。
    pub fn write(&self, folder: &Path, whole: bool) -> Result<(), String> {
        let put = |name: &str, text: String| {
            let next = folder.join(format!("{name}.tmp"));
            fs::write(&next, text)
                .and_then(|()| fs::rename(&next, folder.join(name)))
                .map_err(|e| format!("結果を書けない（{name}）: {e}"))
        };
        put("result.md", self.table(whole))?;
        if let Ok(passed) = self.passed(whole) {
            put("passed.json", format!("{passed:#}\n"))?;
        }
        put("result.json", format!("{:#}\n", self.body))
    }

    /// 人が読む表。
    pub fn table(&self, whole: bool) -> String {
        let body = &self.body;
        let mut out = format!("# 結果：{}\n\n", self.name(&body["outcome"], self.stand_in));
        let mut line = |text: String| {
            let _ = writeln!(out, "{text}");
        };
        if self.stand_in {
            line("**代役で流した。製品がつながったとは言えない。**\n".into());
        }
        for reason in texts(&body["reasons"]) {
            line(format!("- {reason}"));
        }
        let clean = ["igk", "contracts"]
            .iter()
            .all(|from| body[from]["changed"] == false);
        let changed = if clean {
            ""
        } else {
            "（コミットしていない変更がある）"
        };
        line(format!(
            "- 約束の束 {}、IGK {}{changed}",
            text(&body["contracts"]["bundle"]),
            text(&body["igk"]["commit"]),
        ));
        if let Err(why) = self.passed(whole) {
            line(format!("- 合格の記録は残さない：{why}"));
        }
        for warning in texts(&body["warnings"]) {
            line(format!("- 注意：{warning}"));
        }

        line("\n| 製品 | 版 | 代役 | コミット | 照合値 |\n|---|---|---|---|---|".into());
        for (name, product) in body["products"].as_object().into_iter().flatten() {
            let mark = if product["stand_in"] == true {
                "代役"
            } else {
                ""
            };
            let (version, sum) = (
                text(&product["version"]["product"]),
                text(&product["sha256"]),
            );
            let commit = product["commit"].as_str().unwrap_or_default();
            line(format!(
                "| {name} | {version} | {mark} | {commit} | {sum} |"
            ));
        }
        line("\n| 決まり | 結果 | シナリオ |\n|---|---|---|".into());
        for rule in list(&body["rules"]) {
            let name = self.name(&rule["outcome"], rule["stand_in"] == true);
            let by: Vec<&str> = texts(&rule["scenarios"]).collect();
            line(format!(
                "| {} | {name} | {} |",
                text(&rule["rule"]),
                by.join("、")
            ));
        }
        line("\n| シナリオ | 結果 | 内容 | 外した守り |\n|---|---|---|---|".into());
        for row in list(&body["scenarios"]) {
            let name = self.name(&row["outcome"], row["stand_in"] == true);
            let [id, title, about] = ["id", "title", "unguarded"].map(|key| text(&row[key]));
            line(format!("| {id} | {name} | {title} | {about} |"));
        }
        for row in list(&body["scenarios"]).filter(|row| row["outcome"] != "pass") {
            line(format!("\n## {}\n", text(&row["id"])));
            for reason in texts(&row["reasons"]) {
                line(format!("- {}", reason.replace('\n', " ")));
            }
            line("\n残した場所：\n".into());
            for flow in list(&row["flows"]) {
                let side = if flow["guarded"] == true {
                    "守りあり"
                } else {
                    "守りを外した"
                };
                let name = self.name(&flow["outcome"], false);
                line(format!(
                    "- {side}、順番 {}、{}回目（{name}）：`{}`",
                    flow["order"],
                    flow["repeat"],
                    text(&flow["place"])
                ));
            }
        }
        out
    }

    fn name(&self, outcome: &Value, stand_in: bool) -> &'static str {
        match (outcome.as_str(), stand_in) {
            (Some("pass"), true) => "合格（代役）",
            (Some("pass"), false) => "合格",
            (Some("fail"), _) => "不合格",
            (Some("invalid"), _) => "無効",
            _ => "未確認",
        }
    }
}

fn push(to: &mut Value, item: Option<impl Into<Value>>) {
    if let (Some(items), Some(item)) = (to.as_array_mut(), item) {
        items.push(item.into());
    }
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or("不明")
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn texts(value: &Value) -> impl Iterator<Item = &str> {
    list(value).map(text)
}
