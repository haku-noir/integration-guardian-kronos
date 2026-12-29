//! シナリオの一覧。

use serde_json::{Value, json};

use crate::actor::{Agent, Ask, Entries, Person, named};
use crate::acz;
use crate::busy;
use crate::collection_hidden;
use crate::collections_untouched;
use crate::copies;
use crate::current;
use crate::examples;
use crate::filtered;
use crate::git_basis;
use crate::hidden;
use crate::index_denied;
use crate::index_kbp;
use crate::index_linked;
use crate::index_links;
use crate::index_wmh;
use crate::init::one_after_another;
use crate::open_kbp;
use crate::outage;
use crate::person_only;
use crate::plan::Unguarded;
use crate::redact;
use crate::refusal;
use crate::restore;
use crate::round;
use crate::scenario::Scenario;
use crate::search_current;
use crate::search_linked;
use crate::search_restricted;
use crate::search_sealed;
use crate::search_tighten;
use crate::sends::Sent;
use crate::trial::{Step, Trial};
use crate::untouched;
use crate::versions;
use crate::visibility;
use crate::withheld_count;

pub fn all() -> Vec<Scenario> {
    use Sent::{
        Capture, ProposalAccept, ProxyAccept, ReviewCancel, RunReport, TaskAccept, TaskAdd,
        TaskCancel,
    };
    let mut all = outage::all();
    all.extend([
        capture_reply_lost(),
        TaskAdd.reply_lost("S7-task-add", "起票を保存した後、返事の前に落ちて、送り直す"),
        RunReport.reply_lost("S7-run-report", "報告を保存した後、返事の前に落ちて、送り直す"),
        TaskAccept.reply_lost(
            "S7-task-accept",
            "受入を保存した後、返事の前に落ちて、送り直す。守りを外しても受入は1回なので、答えで見る",
        ),
        ProposalAccept.reply_lost(
            "S7-accept",
            "採用を保存した後、返事の前に落ちて、送り直す。守りを外しても採用は1回なので、答えで見る",
        ),
        ProxyAccept.reply_lost(
            "S7-accept-proxy",
            "エージェントが代わりに記録した採用の、返事の前に落ちて、送り直す",
        ),
        ReviewCancel.reply_lost(
            "S7-review-cancel-kbp",
            "代理で採用した改訂を、利用者が取り消す。返事の前に落ちて、送り直す",
        ),
        TaskCancel.reply_lost(
            "S7-review-cancel-wmh",
            "代理の受入を、利用者が取り消す。返事の前に落ちて、送り直す",
        ),
        Capture.stopped_before("S7-before-capture", "投入の、保存の前に落ちて、送り直す"),
        TaskAdd.stopped_before("S7-before-task-add", "起票の、保存の前に落ちて、送り直す"),
        RunReport.stopped_before("S7-before-run-report", "報告の、保存の前に落ちて、送り直す"),
        TaskAccept.stopped_before("S7-before-task-accept", "受入の、保存の前に落ちて、送り直す"),
        ProposalAccept.stopped_before("S7-before-accept", "採用の、保存の前に落ちて、送り直す"),
        one_after_another("S10-init-wmh-first", ["wmh", "kbp"]),
        one_after_another("S10-init-kbp-first", ["kbp", "wmh"]),
    ]);
    all.push(busy::refused());
    all.push(versions::init());
    all.extend(person_only::all());
    all.push(crate::proxy_inbox::wmh());
    all.push(crate::grant_history::scenario());
    all.push(crate::tightened_after::scenario());
    all.push(crate::acz_gone_after::scenario());
    all.push(crate::kbp_remade_after::scenario());
    all.push(crate::acz_deleted_after::scenario());
    all.push(crate::kbp_origin_given::scenario());
    all.push(crate::person_only_acz::scenario());
    all.push(crate::kbp_hasty::scenario());
    all.push(crate::proxy_inbox::kbp());
    all.push(crate::kbp_two_changes::scenario());
    all.push(crate::search_order_kbp::scenario());
    all.extend(restore::all());
    all.extend(visibility::all());
    all.extend(hidden::all());
    all.extend(index_wmh::all());
    all.extend(index_denied::all());
    all.extend(index_kbp::all());
    all.extend(index_linked::all());
    all.extend(index_links::all());
    all.extend(open_kbp::all());
    all.extend(git_basis::all());
    all.extend(withheld_count::all());
    all.extend(refusal::all());
    all.extend(filtered::all());
    all.extend(search_sealed::all());
    all.extend(search_restricted::all());
    all.extend(search_linked::all());
    all.extend(search_tighten::all());
    all.extend(search_current::all());
    all.extend(collection_hidden::all());
    all.extend(copies::all());
    all.extend(current::all());
    all.extend(examples::all());
    all.extend(untouched::all());
    all.extend(collections_untouched::all());
    all.extend(redact::all());
    all.push(crate::redact_after::scenario());
    all.push(crate::wmh_records::scenario());
    all.push(crate::kbp_source_pending::scenario());
    all.push(crate::kbp_excerpt_pending::scenario(false));
    all.push(crate::kbp_excerpt_pending::scenario(true));
    all.push(crate::wmh_erased_away::scenario());
    all.push(crate::wmh_erased_away::cited());
    all.push(crate::kbp_relinked::scenario());
    all.extend(crate::kbp_redact::all());
    all.push(crate::kbp_redact_resend::scenario());
    all.push(crate::kbp_redact_views::scenario());
    all.extend(round::all());
    all.extend(acz::all());
    all
}

/// 変更の返事にある、初めの対象の参照。
pub(crate) fn made(reply: &Value) -> Value {
    reply["data"]["items"][0]["ref"].clone()
}

/// 用意のできた場所。
pub struct Stage<'t> {
    pub(crate) t: &'t Trial<'t>,
    /// 管理者と、エージェント。
    pub person: Person<'t>,
    pub agent: Agent<'t>,
    /// それぞれの担当の参照。
    pub admin: String,
    pub lead: String,
    /// `kbp init` に登録した自動処理の参照。KBPがなければ、空。
    pub automation: String,
    /// `wmh init` の直後の位置。用意したものも、この後の変化に入る。
    pub since: String,
}

impl<'t> Stage<'t> {
    /// WMHの領域と担当を作る。`with_kbp` なら、KBPの領域も作り、WMHにつなぐ。
    pub fn new(t: &'t Trial, with_kbp: bool) -> Step<Stage<'t>> {
        let text = |value: &Value| {
            let found = value.as_str().map(str::to_owned);
            found.ok_or_else(|| format!("担当の参照がない: {value}"))
        };
        let nobody = t.person("");
        let init = nobody.ask("wmh", "WMHを作る", &["init"]);
        let init = init.input(json!({"admin_name": "架空の利用者"}));
        let admin = text(&change(t, init)?["data"]["admin"])?;
        let person = t.person(&admin);
        let since = if with_kbp {
            String::new()
        } else {
            person.position("初めの位置")?
        };
        let mut automation = String::new();
        if with_kbp {
            automation = actor(t, &person, "KBPの自動処理", "automation")?;
            join(t, &admin, &automation)?;
        }
        let lead = actor(t, &person, "架空の担当", "agent")?;
        let agent = t.agent("claude", &lead)?;
        Ok(Stage {
            t,
            person,
            agent,
            admin,
            lead,
            automation,
            since,
        })
    }

    /// 用意のための変更。成功していなければ、続けられない。
    pub fn change(&self, ask: Ask) -> Step<Value> {
        change(self.t, ask)
    }
}

/// WMHに担当を足す。返すのは、担当の参照。
pub(crate) fn actor(t: &Trial, person: &Person, name: &str, kind: &str) -> Step<String> {
    let ask = person.ask("wmh", name, &["actor", "add"]);
    let added = change(t, ask.input(json!({"name": name, "kind": kind})))?;
    let added = made(&added);
    let added = added.as_str().map(str::to_owned);
    added.ok_or_else(|| format!("担当の参照がない: {name}"))
}

/// WMHにつないだKBPの領域を、`automation` を登録して作る。
pub(crate) fn join(t: &Trial, admin: &str, automation: &str) -> Step<()> {
    let nobody = t.person("");
    let init = nobody.ask("kbp", "KBPを作る", &["init"]);
    let input = json!({"admin": admin, "automation": automation});
    change(t, init.input(input)).map(drop)
}

fn change(t: &Trial, ask: Ask) -> Step<Value> {
    ask.op(&t.id()).run()?.succeeded()?.reply()
}

/// IGK-3：投入の返事が届かず、同じ操作IDで送り直しても、投入は1件だけ残る。
pub fn capture_reply_lost() -> Scenario {
    Scenario::draft(
        "S7-capture-reply",
        &["IGK-3"],
        "投入を保存した後、返事の前に落ちて、送り直す",
    )
    .uses(&["wmh", "kbp"])
    .fault(
        &["1回目"],
        json!({"name": "返事を捨てる", "product": "kbp", "op": "capture", "do": "drop_reply"}),
    )
    .checks(&[
        "1回目の後の投入",
        "1回目の投入の中身",
        "送り直しが成功した",
        "最初と同じ返事",
        "送り直しの後の投入",
        "1回目の投入の中身が変わらない",
        "送り直しの投入の中身",
        "送り直しの後の一覧",
        "resolve と show の答えの違い",
        "show と links の発端の違い",
    ])
    .unguarded(
        Unguarded::new("送り直しの操作IDを新しくする")
            .fault(
                &["送り直し"],
                json!({"name": "操作IDを作り直す", "product": "kbp", "op": "capture", "nth": 2,
                       "do": "rewrite_call", "args": {"set": {"--op": "new"}}}),
            )
            .falls("最初と同じ返事", false)
            // Aは1回目の投入、Bは送り直しで増えた投入。
            .falls("送り直しの後の投入", json!(["A", "B"]))
            .falls("送り直しの後の一覧", json!(["A", "B"])),
    )
    .steps(|t| {
        let Stage { agent, person, .. } = Stage::new(t, true)?;
        let (op, source) = (t.id(), agent.source());
        let body = "架空の気づき";
        let send = |label| {
            let ask = agent.ask("kbp", label, &["capture"]).op(&op);
            ask.input(json!({ "body": body })).run()
        };
        let content = |entries: &Entries, entry: &Value| {
            let entry = entry.as_str().unwrap_or_default();
            entries.saved.get(entry).cloned()
        };

        // 返事は届かない。製品が出した返事を、中継役の記録から読む。
        let first = send("1回目")?.real_reply()?;
        let a = made(&first);
        let before = person.entries("1回目の後", &source)?;
        let names = named(before.saved.keys(), &[("A", &a)]);
        t.check("1回目の後の投入", &before.links, names, json!(["A"]));
        let kept = content(&before, &a);
        let sent = Some((body.to_owned(), json!(source)));
        t.check("1回目の投入の中身", &before.links, kept == sent, true);

        let again = send("送り直し")?;
        let reply = again.reply()?;
        t.check("送り直しが成功した", &again, reply["ok"].clone(), true);
        t.check("最初と同じ返事", &again, reply == first, true);

        let after = person.entries("送り直しの後", &source)?;
        let b = made(&reply);
        let names = [("A", &a), ("B", &b)];
        let saved = named(after.saved.keys(), &names);
        t.check("送り直しの後の投入", &after.links, saved, json!(["A"]));
        let same = content(&after, &a) == kept;
        t.check("1回目の投入の中身が変わらない", &after.links, same, true);
        let same = content(&after, &b) == sent;
        t.check("送り直しの投入の中身", &after.links, same, true);
        let listed = named(&after.listed, &names);
        t.check("送り直しの後の一覧", &after.links, listed, json!(["A"]));
        let split = named(before.split.iter().chain(&after.split), &names);
        t.check(
            "resolve と show の答えの違い",
            &after.links,
            split,
            json!([]),
        );
        let differ = before.sources_differ.iter().chain(&after.sources_differ);
        let differ = named(differ, &names);
        t.check(
            "show と links の発端の違い",
            &after.links,
            differ,
            json!([]),
        );
        Ok(())
    })
}
