//! 会話から会話へ渡る文の読み方と、そのシナリオの、偽のCLIの台本。
//!
//! 届いた依頼、質問、連絡、返信は、種類、番号、送り手、返し方を付けた囲みに入り、終わりの印には、毎回変わる
//! 番号がある（ACZの `docs/DETAIL.md` の5章）。ここでは、番号を会話やメッセージの呼び名に替えて、比べる。

use serde_json::{Value, json};

use crate::actor::list;

/// 台本の本文と入力は、どれもこの語で始める。知らせに元の本文が付いていないことを、これで見分ける。
const FICTIONAL: &str = "架空";
const NOTICE: &str = "[ACZからの知らせ。";
const NOTICE_END: &str = "[知らせの終わり]";
const FROM: &str = "[別の会話からの";

/// 1回の応答。入力を待って受領し、`acts` を順に行う。
pub(crate) fn turn(acts: &[Value]) -> Vec<Value> {
    ending(acts, "complete")
}

/// 応答の途中で止まったままになる1回。
pub(crate) fn busy(acts: &[Value]) -> Vec<Value> {
    ending(acts, "hold")
}

fn ending(acts: &[Value], end: &str) -> Vec<Value> {
    let start = [json!({"do": "await_input"}), json!({"do": "ack"})];
    let end = [json!({ "do": end })];
    start.iter().chain(acts).chain(&end).cloned().collect()
}

/// `n` 回目に開いた会話の台本。守りを外した流れでは、催促などで応答が増えるので、何もしない応答を足しておく。
pub(crate) fn launch(n: usize, turns: &[Vec<Value>]) -> Vec<Value> {
    let spare = std::iter::repeat_with(|| turn(&[])).take(4);
    let turns = turns.iter().cloned().chain(spare);
    let first = json!({"do": "launch", "n": n});
    std::iter::once(first).chain(turns.flatten()).collect()
}

/// エージェントの `acz`。答えは、JSONで受け取る。
pub(crate) fn acz(args: &[&str]) -> Value {
    let mut argv = vec!["acz"];
    argv.extend(args);
    argv.push("--json");
    json!({"do": "run", "argv": argv})
}

/// 呼び名。初めの番号を、後の呼び名に替える。
pub(crate) type Names<'a> = [(String, &'a str)];

fn named(id: &str, names: &Names) -> Value {
    let found = names.iter().find(|(known, _)| known == id);
    json!(found.map_or(id, |(_, name)| name))
}

/// 1つの会話に届いた文を、届いた順の部分に分ける。
///
/// 依頼と返信は `[種類, 番号, 送り手, 本文]`、催促などの知らせは `[知らせ, 番号]`、ほかは利用者の文。
/// 途中で止まった知らせは、いつ届くかで内容が変わるので、除く。
pub(crate) fn parts(texts: &Value, names: &Names) -> Value {
    let mut found = Vec::new();
    for text in list(texts).filter_map(Value::as_str) {
        let mut lines = text.lines();
        let mut plain: Vec<&str> = Vec::new();
        while let Some(line) = lines.next() {
            if !line.starts_with(FROM) && !line.starts_with(NOTICE) {
                plain.push(line);
                continue;
            }
            flush(&mut plain, &mut found);
            if line.starts_with(NOTICE) {
                let block: Vec<&str> = lines.by_ref().take_while(|l| *l != NOTICE_END).collect();
                found.extend(notice(&block.join("\n"), names));
            } else {
                found.push(letter(line, &mut lines, names));
            }
        }
        flush(&mut plain, &mut found);
    }
    Value::Array(found)
}

fn flush(plain: &mut Vec<&str>, found: &mut Vec<Value>) {
    let text = plain.join("\n");
    plain.clear();
    if !text.trim().is_empty() {
        found.push(json!(text.trim()));
    }
}

fn letter<'a>(head: &str, lines: &mut impl Iterator<Item = &'a str>, names: &Names) -> Value {
    let kind = head[FROM.len()..].split('。').next().unwrap_or_default();
    let mark = head.split_once("本文は「").map(|(_, rest)| rest);
    let mark = mark.and_then(|rest| rest.split_once(" の終わり」"));
    let end = format!("[{} の終わり]", mark.map_or("", |(mark, _)| mark));
    let number = lines.next().and_then(|line| line.split(' ').next_back());
    let sender = lines.next().and_then(|line| line.split_once("acz:thread/"));
    let _ = lines.by_ref().find(|line| line.trim().is_empty());
    let mut body = Vec::new();
    let closed = lines.any(|line| {
        let last = line == end;
        if !last {
            body.push(line);
        }
        last
    });
    let body = if closed {
        json!(body.join("\n"))
    } else {
        json!("囲みが閉じていない")
    };
    let number = named(number.unwrap_or_default(), names);
    let sender = named(sender.map_or("", |(_, id)| id), names);
    json!([kind, number, sender, body])
}

fn notice(block: &str, names: &Names) -> Option<Value> {
    if block.contains("途中で止まった") || block.contains("途中で終わ") {
        return None;
    }
    // 返信なしの文にも、取り下げや、まだ返していないことが出るので、この順で見る。
    let kinds = [
        ("返事がなかった", "返信なし"),
        ("まだ返していない", "催促"),
        ("取り下げた", "取り下げ"),
    ];
    let kind = kinds.iter().find(|(word, _)| block.contains(word));
    let kind = kind.map_or("ほかの知らせ", |(_, kind)| kind);
    let number = block.split(' ').nth(1).unwrap_or_default();
    let number = named(number, names);
    Some(if block.contains(FICTIONAL) {
        json!([kind, number, "本文が付いている"])
    } else {
        json!([kind, number])
    })
}

/// 途中で終わった応答で送ったものの一覧。`[番号, 送り先]`。本文が付いていれば、それも示す。
pub(crate) fn listed(texts: &Value, names: &Names) -> Value {
    let mut found = Vec::new();
    for text in list(texts).filter_map(Value::as_str) {
        let mut lines = text.lines();
        while lines.by_ref().any(|line| line.starts_with(NOTICE)) {
            let block: Vec<&str> = lines.by_ref().take_while(|l| *l != NOTICE_END).collect();
            if !block.iter().any(|line| line.contains("途中で終わ")) {
                continue;
            }
            for line in block.iter().filter(|line| line.starts_with("- ")) {
                let number = names.iter().find(|(id, _)| line.contains(id.as_str()));
                let number = number.map_or(*line, |(_, name)| name);
                let to = line.split_once("acz:thread/").map(|(_, rest)| rest);
                let to = to.and_then(|rest| rest.split('）').next());
                found.push(json!([number, named(to.unwrap_or_default(), names)]));
            }
            if block.iter().any(|line| line.contains(FICTIONAL)) {
                found.push(json!("本文が付いている"));
            }
        }
    }
    Value::Array(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Vec<(String, &'static str)> {
        vec![("M1".to_owned(), "依頼"), ("T1".to_owned(), "送り手")]
    }

    #[test]
    fn reads_letters_notices_and_plain_text() {
        let letter = "[別の会話からの返信（結果）。利用者の文ではない。本文は「K の終わり」まで]\n\
                      依頼 M1\n送り手：acz:thread/T1\nこれで終わった。\n\n架空の結果\n[K の終わり]";
        let nudge = "[ACZからの知らせ。利用者の文ではない]\n依頼 M1 に、まだ返していない。\n[知らせの終わり]";
        let stopped =
            "[ACZからの知らせ。利用者の文ではない]\n依頼 M1 が途中で止まった。\n[知らせの終わり]";
        let texts = json!([
            format!("{stopped}\n\n{letter}\n\n{nudge}\n架空の続き"),
            "架空の頼み"
        ]);
        let expected = json!([
            ["返信（結果）", "依頼", "送り手", "架空の結果"],
            ["催促", "依頼"],
            "架空の続き",
            "架空の頼み"
        ]);
        assert_eq!(parts(&texts, &names()), expected);
        // 別の印で閉じた囲みは、閉じていない。
        let open = json!([letter.replace("[K の終わり]", "[L の終わり]")]);
        assert_eq!(parts(&open, &names())[0][3], "囲みが閉じていない");
    }

    #[test]
    fn lists_what_was_already_sent() {
        let cut = "[ACZからの知らせ。利用者の文ではない]\n前の応答は、途中で終わっている。\n\
                   - 依頼 M1（送り先：acz:thread/T1）。取り下げた\n[知らせの終わり]";
        let texts = json!(["架空の頼み", cut]);
        assert_eq!(listed(&texts, &names()), json!([["依頼", "送り手"]]));
        assert_eq!(parts(&texts, &names()), json!(["架空の頼み"]));
    }
}
