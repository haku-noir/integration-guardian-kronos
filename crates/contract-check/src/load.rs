//! 約束のフォルダ（`contracts/`）から、1製品分を読む。

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::Contract;

pub fn load(contracts: &Path, product: &str) -> Result<Contract, String> {
    let read = |name: String| -> Result<Value, String> {
        let bytes =
            fs::read(contracts.join(&name)).map_err(|e| format!("{name} を読めない: {e}"))?;
        serde_json::from_slice(&bytes).map_err(|e| format!("{name} がJSONでない: {e}"))
    };
    let bundle = read("bundle.json".into())?;
    let version = bundle["contract"]
        .as_str()
        .ok_or("bundle.json に約束の版がない")?;
    Contract::new(
        version,
        &read(format!("{product}-io/ops.json"))?,
        &read(format!("{product}-io/{product}.schema.json"))?,
    )
}
