//! ACZがTurnの準備で変化を読み終えられなかったときに足すものを、2回の比べから外す。付くかどうかも、
//! 数も、混み具合で変わるため。ACZが待ちで打ち切るシナリオ（[`crate::plan::Plan::hurried`]）だけで使う。
//!
//! 外すのは、エージェントに渡す文の「…の公開範囲の変化を、…確かめ直せていない」の行だけを持つ知らせの枠と、
//! 利用者への知らせ `values_late`。枠を外して空になった発言と、渡したものは、詰める。ほかの行と知らせは残す。

use serde_json::{Value, json};

/// ACZが、自分の足した文を挟む行（ACZの `letters.rs`）。
const HEAD: &str = "[ACZからの知らせ。利用者の文ではない]\n";
const FOOT: &str = "\n[知らせの終わり]";

/// 行の全体が、読み直しが間に合わなかったことだけを言っているか。
fn late_line(line: &str) -> bool {
    let rest = ["WMH", "KBP"].iter().find_map(|product| {
        line.strip_prefix(product)?
            .strip_prefix("の公開範囲の変化を、")?
            .strip_suffix("確かめ直せていない。")
    });
    let since = |rest: &str| {
        let time = rest.strip_suffix(" の後、");
        let time = time.is_some_and(|at| {
            !at.is_empty()
                && at
                    .chars()
                    .all(|c| c.is_ascii_digit() || "-:.TZ+".contains(c))
        });
        time || rest == "まだ一度も、"
    };
    rest.is_some_and(since)
}

/// 文の中の、読み直しが間に合わなかった行だけを持つ枠を、後の空き行と一緒に外す。
fn unframed(text: &str) -> String {
    let (mut kept, mut rest) = (String::new(), text);
    while let Some(at) = rest.find(HEAD) {
        let (before, from) = rest.split_at(at);
        kept.push_str(before);
        let inside = &from[HEAD.len()..];
        let line = inside.split_once(FOOT).filter(|(line, _)| late_line(line));
        match line {
            Some((_, after)) => {
                let next = after.trim_start_matches('\n');
                // 後に何もなければ、前の空き行が残らないようにする。
                if next.is_empty() {
                    kept.truncate(kept.trim_end_matches('\n').len());
                }
                rest = next;
            }
            None => {
                kept.push_str(HEAD);
                rest = inside;
            }
        }
    }
    kept.push_str(rest);
    kept
}

/// 配列の中で、まるごと外すもの。枠を外して空になった文と、`values_late` の知らせ。
fn gone(before: &Value, after: &Value) -> bool {
    let emptied = |before: &Value, after: &Value| before != after && after == "";
    emptied(before, after)
        || emptied(&before["text"], &after["text"])
        || after["kind"] == "values_late"
}

/// 記録の1行の中から、混み具合で付くものを外す。
pub fn drop_late(value: &mut Value) {
    match value {
        Value::String(text) => {
            if text.contains(HEAD) {
                *text = unframed(text);
            }
        }
        Value::Array(items) => {
            let mut removed = Vec::new();
            let mut kept = Vec::new();
            for mut item in std::mem::take(items) {
                let before = item.clone();
                drop_late(&mut item);
                if gone(&before, &item) {
                    removed.push(before);
                    continue;
                }
                // 前の発言を外した分だけ、番号を詰める。
                if let Some(no) = item["no"].as_u64().filter(|_| item["text"].is_string()) {
                    let earlier = |one: &&Value| one["no"].as_u64().is_some_and(|gone| gone < no);
                    let fewer = removed.iter().filter(earlier).count() as u64;
                    item["no"] = json!(no - fewer);
                }
                kept.push(item);
            }
            *items = kept;
        }
        Value::Object(map) => {
            let unread = |map: &serde_json::Map<String, Value>| {
                let notices = map.get("notices").and_then(Value::as_array);
                let late = |one: &&Value| one["kind"] == "values_late" && one["read"] == false;
                notices.map_or(0, |all| all.iter().filter(late).count() as u64)
            };
            let dropped = unread(map);
            let text = map.get("text").cloned();
            map.values_mut().for_each(drop_late);
            if let Some(count) = map.get("unread").and_then(Value::as_u64) {
                map.insert("unread".into(), json!(count.saturating_sub(dropped)));
            }
            // 渡したものの大きさは、文の長さ。
            let now = map.get("text").and_then(Value::as_str);
            let changed = text.as_ref().and_then(Value::as_str) != now;
            if let Some(bytes) = now.filter(|_| changed).map(str::len)
                && map.contains_key("bytes")
            {
                map.insert("bytes".into(), json!(bytes));
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(say: &str) -> String {
        format!("{HEAD}{say}{FOOT}")
    }

    const AT: &str = "2030-04-01T10:20:00.000Z";

    #[test]
    fn only_the_frames_of_the_late_line_are_removed() {
        let late = block(&format!(
            "KBPの公開範囲の変化を、{AT} の後、確かめ直せていない。"
        ));
        let never = block("WMHの公開範囲の変化を、まだ一度も、確かめ直せていない。");
        let other = block("守ることが変わった。");
        let given = |text: &str| unframed(text);
        assert_eq!(given(&late), "");
        assert_eq!(given(&format!("{late}\n\n{never}\n\n架空の文")), "架空の文");
        assert_eq!(given(&format!("{other}\n\n{late}")), other);
        assert_eq!(
            given(&format!("{other}\n\n{late}\n\n架空の文")),
            format!("{other}\n\n架空の文")
        );
        // ほかの行がある枠、時刻の所にほかのものがある行は、そのまま比べる。
        let more = block(&format!(
            "KBPの公開範囲の変化を、{AT} の後、確かめ直せていない。\n架空の行"
        ));
        let named = block("KBPの公開範囲の変化を、架空の文書 の後、確かめ直せていない。");
        assert_eq!(given(&more), more);
        assert_eq!(given(&named), named);
    }

    /// 枠があった回となかった回が、同じになる。
    #[test]
    fn a_turn_with_and_without_the_line_looks_the_same() {
        let late = block(&format!(
            "WMHの公開範囲の変化を、{AT} の後、確かめ直せていない。"
        ));
        let said = |no: u64, text: &str| json!({"no": no, "text": text});
        let mut with = json!({
            "utterances": [said(1, &late), said(2, "架空の文")],
            "added": [late],
            "given": [{"text": late, "bytes": late.len()},
                      {"text": format!("{late}\n\n架空"), "bytes": 999}],
            "notices": [{"kind": "values_late", "read": false}, {"kind": "other", "read": false}],
            "unread": 2,
        });
        let without = json!({
            "utterances": [said(1, "架空の文")],
            "added": [],
            "given": [{"text": "架空", "bytes": 6}],
            "notices": [{"kind": "other", "read": false}],
            "unread": 1,
        });
        drop_late(&mut with);
        assert_eq!(with, without);
    }
}
