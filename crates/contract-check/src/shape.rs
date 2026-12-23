//! 約束の形（JSON Schema）のうち、約束が使っている書き方だけに対応した照合。
//! 対応していない書き方は、読み飛ばさずに、読み込みで止める。

use std::collections::{BTreeMap, BTreeSet};

use regex::Regex;
use serde_json::{Map, Value};

use crate::reference;

const TYPES: [&str; 6] = ["object", "array", "string", "integer", "boolean", "null"];

/// 合わない1か所。
pub(crate) struct Issue {
    pub at: String,
    pub message: String,
    /// 参照の書き方の違い。
    pub reference: bool,
}

pub(crate) struct Shapes {
    defs: BTreeMap<String, Shape>,
}

/// 1つの形。書かれた制約は、すべて同時に効く（`$ref` の隣に書いたものも）。
#[derive(Default)]
struct Shape {
    reference: Option<String>,
    /// 参照を置く場所（`*_ref` を指すか、製品の参照の正規表現を直接書いた所）。
    holds_ref: bool,
    /// `time` を指す所。
    holds_time: bool,
    any_of: Vec<Shape>,
    constant: Option<Value>,
    choices: Option<Vec<Value>>,
    kind: Option<String>,
    pattern: Option<Regex>,
    minimum: Option<i64>,
    min_length: Option<u64>,
    max_length: Option<u64>,
    min_items: Option<u64>,
    min_properties: Option<u64>,
    required: Vec<String>,
    properties: BTreeMap<String, Shape>,
    /// 知らない項目を断る。
    closed: bool,
    /// 知らない項目の形。
    additional: Option<Box<Shape>>,
    items: Option<Box<Shape>>,
}

impl Shapes {
    pub fn compile(schema: &Value) -> Result<Shapes, String> {
        let mut root = schema.as_object().ok_or("形がオブジェクトでない")?.clone();
        root.remove("$schema");
        root.remove("$id");
        let names = match root.remove("$defs") {
            Some(Value::Object(names)) => names,
            _ => return Err("$defs がない".into()),
        };
        compile(&Value::Object(root), &names)?;
        let defs = names
            .iter()
            .map(|(name, value)| {
                let shape = compile(value, &names).map_err(|e| format!("$defs.{name}: {e}"))?;
                Ok((name.clone(), shape))
            })
            .collect::<Result<_, String>>()?;
        Ok(Shapes { defs })
    }

    pub fn has(&self, name: &str) -> bool {
        self.defs.contains_key(name)
    }

    /// 合わない所を返す。`name` は `has` で確かめたもの。
    pub fn validate(&self, name: &str, value: &Value, path: &str) -> Vec<Issue> {
        let mut found = Vec::new();
        self.walk(&self.defs[name], value, path, &mut found);
        // 同じ場所を、指す側と指される側の両方が参照とすることがある。
        let mut seen = BTreeSet::new();
        found.retain(|i| !i.reference || seen.insert(i.at.clone()));
        found
    }

    fn walk(&self, shape: &Shape, value: &Value, path: &str, found: &mut Vec<Issue>) {
        let issue = |at: String, message: String, reference: bool| Issue {
            at,
            message,
            reference,
        };
        if let Value::String(text) = value {
            if shape.holds_ref
                && let Some(message) = reference::problem(text)
            {
                found.push(issue(path.to_owned(), message.into(), true));
            }
            if shape.holds_time && humantime::parse_rfc3339(text).is_err() {
                found.push(issue(path.to_owned(), "実在する日時でない".into(), false));
            }
        }
        let mut fail = |message: String| found.push(issue(path.to_owned(), message, false));
        if let Some(kind) = &shape.kind {
            let fits = match kind.as_str() {
                "object" => value.is_object(),
                "array" => value.is_array(),
                "string" => value.is_string(),
                "integer" => value.is_i64() || value.is_u64(),
                "boolean" => value.is_boolean(),
                _ => value.is_null(),
            };
            if !fits {
                return fail(format!("型が {kind} でない"));
            }
        }
        if shape.constant.as_ref().is_some_and(|c| c != value) {
            fail("決まった値でない".into());
        }
        if shape.choices.as_ref().is_some_and(|c| !c.contains(value)) {
            fail("選べない値".into());
        }
        if let (Some(minimum), Some(number)) = (shape.minimum, value.as_f64())
            && number < minimum as f64
        {
            fail("小さすぎる".into());
        }
        match value {
            Value::String(text) => {
                let length = text.chars().count() as u64;
                if shape.min_length.is_some_and(|n| length < n)
                    || shape.max_length.is_some_and(|n| length > n)
                {
                    fail("長さが合わない".into());
                }
                if shape.pattern.as_ref().is_some_and(|p| !p.is_match(text)) {
                    fail("書き方が合わない".into());
                }
            }
            Value::Array(items) => {
                if shape.min_items.is_some_and(|n| (items.len() as u64) < n) {
                    fail("少なすぎる".into());
                }
                if let Some(of) = &shape.items {
                    for (i, item) in items.iter().enumerate() {
                        self.walk(of, item, &format!("{path}[{i}]"), found);
                    }
                }
            }
            Value::Object(map) => {
                for key in shape.required.iter().filter(|k| !map.contains_key(*k)) {
                    fail(format!("{key} がない"));
                }
                if shape.min_properties.is_some_and(|n| (map.len() as u64) < n) {
                    fail("項目が少ない".into());
                }
                for (key, item) in map {
                    let at = format!("{path}.{key}");
                    match shape.properties.get(key).or(shape.additional.as_deref()) {
                        Some(of) => self.walk(of, item, &at, found),
                        None if shape.closed => {
                            found.push(issue(at, "知らない項目".into(), false));
                        }
                        None => {}
                    }
                }
            }
            _ => {}
        }
        if let Some(name) = &shape.reference {
            self.walk(&self.defs[name], value, path, found);
        }
        // どれにも合わなければ、違いの一番少ない形との違いを示す。
        let closest = shape.any_of.iter().map(|branch| {
            let mut errors = Vec::new();
            self.walk(branch, value, path, &mut errors);
            errors
        });
        // 同じ数なら、参照として調べられた方を採る。
        let rank = |issues: &Vec<Issue>| {
            let shapes = issues.iter().filter(|i| !i.reference).count();
            (shapes, shapes == issues.len())
        };
        found.extend(closest.min_by_key(rank).unwrap_or_default());
    }
}

fn compile(value: &Value, names: &Map<String, Value>) -> Result<Shape, String> {
    let object = value.as_object().ok_or("形がオブジェクトでない")?;
    let mut shape = Shape::default();
    for (key, v) in object {
        let bad = || format!("{key} の書き方に対応していない");
        let count = || v.as_u64().ok_or_else(bad);
        let sub = |v: &Value| compile(v, names);
        match key.as_str() {
            "$ref" => {
                let name = v.as_str().and_then(|s| s.strip_prefix("#/$defs/"));
                let name = name.filter(|n| names.contains_key(*n)).ok_or_else(bad)?;
                shape.holds_ref |= name.ends_with("_ref");
                shape.holds_time = name == "time";
                shape.reference = Some(name.into());
            }
            "anyOf" => {
                let list = v.as_array().filter(|a| !a.is_empty()).ok_or_else(bad)?;
                shape.any_of = list.iter().map(sub).collect::<Result<_, _>>()?;
            }
            "const" => shape.constant = Some(v.clone()),
            "enum" => shape.choices = Some(v.as_array().ok_or_else(bad)?.clone()),
            "type" => {
                let kind = v.as_str().filter(|t| TYPES.contains(t)).ok_or_else(bad)?;
                shape.kind = Some(kind.into());
            }
            "pattern" => {
                let source = v.as_str().ok_or_else(bad)?;
                let product = [
                    "^wmh:", "^kbp:", "^acz:", "^git:", "^(wmh", "^(kbp", "^(acz",
                ];
                shape.holds_ref |= product.iter().any(|p| source.starts_with(p));
                shape.pattern = Some(pattern(source)?);
            }
            "minimum" => shape.minimum = Some(v.as_i64().ok_or_else(bad)?),
            "minLength" => shape.min_length = Some(count()?),
            "maxLength" => shape.max_length = Some(count()?),
            "minItems" => shape.min_items = Some(count()?),
            "minProperties" => shape.min_properties = Some(count()?),
            "required" => {
                let list = v.as_array().ok_or_else(bad)?.iter();
                shape.required = list
                    .map(|k| k.as_str().map(str::to_owned).ok_or_else(bad))
                    .collect::<Result<_, _>>()?;
            }
            "properties" => {
                for (name, item) in v.as_object().ok_or_else(bad)? {
                    shape.properties.insert(name.clone(), sub(item)?);
                }
            }
            "additionalProperties" => match v {
                Value::Bool(open) => shape.closed = !open,
                Value::Object(_) => shape.additional = Some(Box::new(sub(v)?)),
                _ => return Err(bad()),
            },
            "items" => shape.items = Some(Box::new(sub(v)?)),
            "title" | "description" => {}
            _ => return Err(format!("知らない書き方: {key}")),
        }
    }
    Ok(shape)
}

/// Pythonの `re.search` と同じ所に当たる正規表現にする。`$` は、末尾の改行1つの前にも当たる。
/// `^` と `$` は、先頭と末尾に書いたものだけに対応する。
fn pattern(source: &str) -> Result<Regex, String> {
    let (mut escaped, mut in_class, mut end_anchor) = (false, false, false);
    for (i, c) in source.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            ']' => in_class = false,
            _ if in_class => {}
            '[' => in_class = true,
            '^' if i != 0 => return Err(format!("途中の ^ に対応していない: {source}")),
            '$' if i + 1 != source.len() => {
                return Err(format!("途中の $ に対応していない: {source}"));
            }
            '$' => end_anchor = true,
            _ => {}
        }
    }
    let translated = match source.strip_suffix('$') {
        Some(body) if end_anchor => format!(r"{body}(?:\n?\z)"),
        _ => source.to_owned(),
    };
    Regex::new(&translated).map_err(|e| format!("正規表現を読めない: {e}"))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// 期待する値は、Pythonの `re.search` の答え。
    #[test]
    fn anchors_behave_like_python_re_search() {
        let cases = [
            ("^ab$", "ab", true),
            ("^ab$", "ab\n", true),
            ("^ab$", "ab\n\n", false),
            ("^ab$", "\nab", false),
            ("^ab$", "abc", false),
            ("^ab$", "ab\r\n", false),
            (r"^[^\n\r]*$", "1行\n", true),
            (r"^[^\n\r]*$", "1行\n2行", false),
            ("^wmh:.+$", "wmh:x\n", true),
            ("b", "abc", true),
            ("^b", "ab", false),
            (r"a\$", "a$b", true),
            (r"^\d{2}$", "１２", true),
        ];
        for (source, text, expected) in cases {
            let found = pattern(source).unwrap().is_match(text);
            assert_eq!(found, expected, "{source:?} {text:?}");
        }
    }

    #[test]
    fn unsupported_writing_stops_the_load() {
        for bad in [
            json!({"oneOf": [{}]}),
            json!({"format": "uri"}),
            json!({"type": "number"}),
            json!({"type": ["string", "null"]}),
            json!({"$ref": "other.json#/$defs/a"}),
            json!({"$ref": "#/$defs/missing"}),
            json!({"pattern": "a$|b"}),
            json!({"pattern": "a|^b"}),
            json!({"properties": {"x": {"maximum": 1}}}),
        ] {
            let schema = json!({"$defs": {"a": bad}});
            assert!(Shapes::compile(&schema).is_err(), "{bad}");
        }
        assert!(Shapes::compile(&json!({"$defs": {}, "allOf": []})).is_err());
    }

    #[test]
    fn constraints_beside_ref_and_any_of_also_apply() {
        let schema = json!({"$defs": {
            "word": {"type": "string"},
            "short": {"$ref": "#/$defs/word", "maxLength": 2},
            "either": {"anyOf": [{"type": "string"}, {"type": "null"}], "minLength": 2}
        }});
        let shapes = Shapes::compile(&schema).unwrap();
        assert!(shapes.validate("short", &json!("ab"), "$").is_empty());
        assert_eq!(shapes.validate("short", &json!("abc"), "$").len(), 1);
        assert_eq!(shapes.validate("short", &json!(1), "$").len(), 1);
        assert_eq!(shapes.validate("either", &json!("a"), "$").len(), 1);
        assert!(shapes.validate("either", &json!(null), "$").is_empty());
    }
}
