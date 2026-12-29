//! 公開範囲の確認中に、読み手とTurnの範囲で答えを区別する（約束4章、IGK-4・5）。
use crate::actor::list;
use crate::acz_held::read;
use crate::acz_restore::outcome;
use crate::desk::Talk;
use crate::trial::{Call, Step, Trial};
use serde_json::{Value, json};

pub const ALL: &str = "復元後、読み直し前はAIと索引の呼び出し全体を断り、人は読める";
pub const AI: &str = "AIには該当Turnのみ確認待ちとし、それを含む範囲を断る";
pub const LOCAL: &str = "人と索引には自分の側の値と確認中の知らせを返し、索引では題を伏せる";
pub const FINAL: &str = "確認後は送れる相手には返し、送れない相手に本文を返さない";
pub const MARK: &str = "確認前ノ目印";

pub struct Refs {
    early: String,
    on: String,
    range: String,
    other: String,
}

impl Refs {
    pub fn new(a: &Talk, b: &Talk) -> Self {
        let base = format!("acz:thread/{}", a.id());
        Self {
            early: format!("{base}#turn=1"),
            on: format!("{base}#turn=2"),
            range: format!("{base}#turn=1-2"),
            other: format!("acz:thread/{}#turn=1", b.id()),
        }
    }
    fn resolve(&self, t: &Trial, who: &str, when: &str) -> Step<Call> {
        read(
            t,
            who,
            &format!("{when}の{who}の値").replace(':', ""),
            &["resolve", &self.on, &self.other],
        )
    }
    fn thread(&self, t: &Trial, who: &str, when: &str) -> Step<Call> {
        read(
            t,
            who,
            &format!("{when}の{who}の範囲").replace(':', ""),
            &["thread", "read", &self.range],
        )
    }
    pub fn first(&self, t: &Trial) -> Step<()> {
        let mut seen = vec![];
        for who in ["ai:claude", "index", "human"] {
            let a = self.resolve(t, who, "戻した直後")?;
            let b = self.thread(t, who, "戻した直後")?;
            let shown = a.reply()?["data"]["items"].clone();
            let both = list(&shown).filter(|item| item["status"] == "ok").count() == 2;
            seen.push(json!([
                outcome(&a)?,
                outcome(&b)?,
                b.text().contains(MARK),
                both
            ]));
        }
        let call = t.tell(json!({"label":ALL,"reply":seen}))?;
        let refused = json!(["unavailable", "unavailable", false, false]);
        t.check(
            ALL,
            &call,
            json!(seen),
            json!([refused, refused, ["ok", "ok", true, true]]),
        );
        Ok(())
    }
    pub fn pending(&self, t: &Trial, known: &str) -> Step<()> {
        let ai = "ai:claude";
        let values = self.resolve(t, ai, "確認中")?;
        let rows = &values.reply()?["data"]["items"];
        let early = read(
            t,
            ai,
            "まだ開いていないTurn",
            &["thread", "read", &self.early],
        )?;
        let range = self.thread(t, ai, "確認中")?;
        let seen = json!([
            outcome(&values)?,
            rows[0]["status"],
            rows[0].get("title").is_some() || rows[0].get("ai").is_some(),
            rows[1]["status"],
            outcome(&early)?,
            outcome(&range)?,
            range.text().contains(MARK)
        ]);
        t.check(
            AI,
            &range,
            seen,
            json!(["ok", "unavailable", false, "ok", "ok", "unavailable", false]),
        );
        let mut answers = vec![];
        for who in ["index", "human"] {
            let resolve = self.resolve(t, who, "確認中")?;
            let text = self.thread(t, who, "確認中")?;
            let r = resolve.reply()?;
            let row = &r["data"]["items"][0];
            let d = text.reply()?;
            let stale = |v: &Value| {
                list(&v["warnings"]).any(|w| w["code"] == "stale_source")
                    && !v["warnings"].to_string().contains(known)
            };
            let own = row["status"] == "ok"
                && row["ai"] == json!({"all":"allow","except":{}})
                && r["data"]["items"][1]["status"] == "ok";
            let title = row["title"] == "会話"
                && d["data"]["title"].is_null()
                && list(&row["hidden"]).any(|h| h == "title")
                && list(&d["data"]["hidden"]).any(|h| h == "title");
            answers.push(json!([
                own,
                text.text().contains(MARK),
                stale(&r),
                stale(&d),
                title
            ]));
        }
        let call = t.tell(json!({"label":LOCAL,"reply":answers}))?;
        t.check(
            LOCAL,
            &call,
            json!(answers),
            json!([
                [true, true, true, true, true],
                [true, true, true, true, false]
            ]),
        );
        Ok(())
    }
    pub fn confirmed(&self, t: &Trial) -> Step<()> {
        let mut seen = vec![];
        for who in ["ai:codex", "ai:claude"] {
            let r = self.resolve(t, who, "確認後")?.reply()?;
            let text = read(
                t,
                who,
                &format!("確認後の{who}の本文").replace(':', ""),
                &["thread", "read", &self.on],
            )?;
            seen.push(json!([
                r["data"]["items"][0]["status"],
                outcome(&text)?,
                text.text().contains(MARK)
            ]));
        }
        let call = t.tell(json!({"label":FINAL,"reply":seen}))?;
        t.check(
            FINAL,
            &call,
            json!(seen),
            json!([["withheld", "withheld", false], ["ok", "ok", true]]),
        );
        Ok(())
    }
}

/// 自動で渡す知識にたまたま甲が入ると、比較用のTurnも制限を受けてしまう。
pub fn given(desk: &crate::desk::Desk, a: &Talk, b: &Talk, known: &str) -> Step<()> {
    for (talk, n, expected) in [(a, 1, false), (b, 1, false), (a, 2, true)] {
        let given = desk.peek(&format!("{}/turns/{n}/given", talk.at))?;
        let mut rows = list(&given["items"]).filter(|item| {
            item["ref"]
                .as_str()
                .is_some_and(|r| r.split('@').next() == Some(known))
        });
        let valid = if expected {
            rows.any(|item| item["how"] == "opened")
        } else {
            rows.next().is_none()
        };
        if !valid {
            return Err(format!(
                "{}のTurn {n}に渡った知識が違う: {given}",
                talk.folder
            ));
        }
    }
    Ok(())
}
pub fn count(t: &Trial, talk: &Talk, word: &str) -> Step<usize> {
    let got = crate::fake::by_provider(t.place, &talk.folder)?;
    Ok(list(&got["claude"])
        .filter_map(Value::as_str)
        .filter(|s| s.contains(word))
        .count())
}

/// 通知なしでKBPに届かない場合、いつ確かめた値かを実際に渡した入力で見る。
pub fn notice(t: &Trial, talk: &Talk, word: &str) -> Step<bool> {
    let got = crate::fake::by_provider(t.place, &talk.folder)?;
    let mut lines = list(&got["claude"])
        .filter_map(Value::as_str)
        .filter(|s| s.contains(word))
        .flat_map(str::lines);
    let when = regex::Regex::new(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d").map_err(|e| e.to_string())?;
    Ok(lines.any(|line| line.contains("KBP") && line.contains("公開範囲") && when.is_match(line)))
}
