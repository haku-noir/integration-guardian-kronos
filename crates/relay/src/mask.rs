//! 記録に残す前に、秘密を伏せる。伏せるのは記録だけで、呼ぶ側への返事は変えない。

use std::env;
use std::fmt::Write;

use serde_json::{Map, Value, json};

const HIDDEN: &str = "[伏せた値]";
/// `acz open --print` が出すリンクの、番号札の前。
const OPEN: &[u8] = b"#open=";

pub struct Mask {
    /// `ACZ_TOKEN` の値と、JSONの文字列の中に書かれた形。長い順。
    tokens: Vec<Vec<u8>>,
}

/// 値そのものと、JSONの文字列の中に書かれた形。
fn forms(text: &str, raw: &[u8]) -> [Vec<u8>; 2] {
    let quoted = json!(text).to_string();
    let inside = quoted.as_bytes()[1..quoted.len() - 1].to_vec();
    [inside, raw.to_vec()]
}

impl Mask {
    pub fn from_env() -> Mask {
        let mut tokens = Vec::new();
        for (key, value) in env::vars_os() {
            if !key.eq_ignore_ascii_case("ACZ_TOKEN") || value.is_empty() {
                continue;
            }
            tokens.extend(forms(&value.to_string_lossy(), value.as_encoded_bytes()));
        }
        let mut mask = Mask { tokens };
        mask.sort();
        mask
    }

    /// 伏せる値を足す。台本が、呼び出しの途中で秘密を替えるときに使う。
    pub fn add(&mut self, token: &str) {
        if !token.is_empty() {
            self.tokens.extend(forms(token, token.as_bytes()));
            self.sort();
        }
    }

    fn sort(&mut self) {
        self.tokens.sort_by_key(|t| std::cmp::Reverse(t.len()));
    }

    fn hide(&self, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            let rest = &bytes[i..];
            if let Some(token) = self.tokens.iter().find(|t| rest.starts_with(t)) {
                out.extend_from_slice(HIDDEN.as_bytes());
                i += token.len();
            } else if rest.starts_with(OPEN) {
                out.extend_from_slice(OPEN);
                i += OPEN.len();
                let ends = |b: &u8| b.is_ascii_whitespace() || b"\"'\\<>".contains(b);
                let length = bytes[i..].iter().take_while(|b| !ends(b)).count();
                if length > 0 {
                    out.extend_from_slice(HIDDEN.as_bytes());
                    i += length;
                }
            } else {
                out.push(bytes[i]);
                i += 1;
            }
        }
        out
    }

    /// 記録に入れる値。UTF-8なら文字列、そうでなければ `{"hex": "…"}`。
    pub fn text(&self, bytes: &[u8]) -> Value {
        let hidden = self.hide(bytes);
        match String::from_utf8(self.rewritten(&hidden).unwrap_or(hidden)) {
            Ok(text) => Value::String(text),
            Err(e) => {
                let mut hex = String::new();
                for byte in e.as_bytes() {
                    let _ = write!(hex, "{byte:02x}");
                }
                json!({"hex": hex})
            }
        }
    }

    /// 秘密が、書き方を変えて（`\u0074` など）JSONに書かれていたら、読み解いた値を伏せて書き直す。
    fn rewritten(&self, bytes: &[u8]) -> Option<Vec<u8>> {
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let values: Vec<Value> = serde_json::Deserializer::from_slice(bytes)
            .into_iter()
            .collect::<Result<_, _>>()
            .ok()?;
        let hidden: Vec<Value> = values.iter().map(|v| self.value(v.clone())).collect();
        let lines: Vec<String> = hidden.iter().map(Value::to_string).collect();
        (hidden != values).then(|| lines.join("\n").into_bytes())
    }

    /// JSONの中の、すべての文字列とキーを伏せる。
    pub fn value(&self, value: Value) -> Value {
        match value {
            Value::String(text) => self.text(text.as_bytes()),
            Value::Array(items) => items.into_iter().map(|v| self.value(v)).collect(),
            Value::Object(map) => {
                let hidden = map.into_iter().map(|(key, item)| {
                    let key = String::from_utf8_lossy(&self.hide(key.as_bytes())).into_owned();
                    (key, self.value(item))
                });
                Value::Object(hidden.collect())
            }
            other => other,
        }
    }

    /// `WMH_`、`KBP_`、`ACZ_` で始まる環境変数。名前も伏せる。
    pub fn product_env(&self) -> Map<String, Value> {
        env::vars_os()
            .filter_map(|(key, value)| {
                let key = key.to_string_lossy().into_owned();
                let upper = key.to_ascii_uppercase();
                let ours = ["WMH_", "KBP_", "ACZ_"]
                    .iter()
                    .any(|p| upper.starts_with(p));
                let name = String::from_utf8_lossy(&self.hide(key.as_bytes())).into_owned();
                ours.then(|| (name, self.text(value.as_encoded_bytes())))
            })
            .collect()
    }
}
