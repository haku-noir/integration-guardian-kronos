//! ACZを、WMHとKBPに本当につないだ場所の部品。
//!
//! 操作は、ACZの `crates/server/README.md` の口。ACZは、Taskと知識を読むのを、合わせて2秒で打ち切る
//! （ACZの `docs/DETAIL.md` の8章）。混んだ場所では打ち切られるので、知識が届くことは、合否に使わない。

use serde_json::{Value, json};

use crate::desk::{Desk, Talk};
use crate::plan::Varies;
use crate::scenario::Draft;
use crate::scenarios::Stage;
use crate::trial::{Call, Step, Trial};

/// ACZが材料を読むときの呼び出し。`wmh resolve` は、`kbp match` の中で、KBPがWMHを呼ぶ分。
const TIMED: [(&str, &str); 4] = [
    ("kbp", "match"),
    ("wmh", "brief"),
    ("wmh", "task check"),
    ("wmh", "resolve"),
];

/// ACZが打ち切り得る呼び出しを、回数が変わるものとして書く。
pub fn timed(draft: Draft) -> Draft {
    TIMED.into_iter().fold(draft, |draft, (product, op)| {
        let reason = "ACZが、材料を読むのを2秒で打ち切る";
        draft.varies(Varies {
            product,
            op,
            reason,
        })
    })
}

/// KBPの待ちを初めの値にしてから、ACZを起動し、WMHとKBPをつなぐ。返すのは、つなぐ口の返事
/// （WMH、KBPの順）。
pub fn link<'t>(t: &'t Trial<'t>, stage: &Stage) -> Step<(Desk<'t>, [Call; 2])> {
    t.place.usual_waits()?;
    let desk = Desk::open(t)?;
    desk.overlapping();
    let put = |product: &str, body: Value| {
        let path = format!("/api/v1/products/{product}/link");
        desk.change(&format!("{product}をつなぐ"), &path, &t.id(), body)
    };
    let wmh = put("wmh", json!({"user_actor": stage.admin}))?;
    let kbp = put("kbp", json!({}))?;
    Ok((desk, [wmh, kbp]))
}

/// ACZが会話の担当を登録するのを待ち、その参照を返す。
pub fn actor(desk: &Desk, label: &str, talk: &Talk) -> Step<String> {
    let registered = |now: &Value| now["actor"]["ref"].is_string() && now["registering"].is_null();
    let call = desk.until(label, &talk.at, registered)?;
    let reply = call.reply()?;
    let actor = reply["actor"]["ref"].as_str().map(str::to_owned);
    actor.ok_or_else(|| format!("担当がない: {reply}"))
}
