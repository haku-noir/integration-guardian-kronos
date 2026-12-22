//! 呼び出しの記録。1行が1回の呼び出し。鍵を持つ間は、ほかのプロセスが読み書きしない。
//!
//! 通し番号と、使った段は、記録から数える。改行で終わっていない行は、書いている途中で
//! 止まった呼び出しのもので、返事は出ていないため、切り捨てる。

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

pub struct Record {
    file: File,
    rows: Vec<Value>,
    /// 鍵。`Record` を捨てると放される。
    _lock: File,
}

impl Record {
    pub fn open(path: &Path) -> Result<Record, String> {
        let fail = |e: std::io::Error| format!("記録を使えない: {e}");
        let mut lock_path = path.as_os_str().to_owned();
        lock_path.push(".lock");
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lock_path)
            .map_err(fail)?;
        lock.lock().map_err(fail)?;
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(fail)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(fail)?;
        let end = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        let rows = bytes[..end]
            .split(|&b| b == b'\n')
            .filter(|line| !line.is_empty())
            .map(serde_json::from_slice)
            .collect::<Result<Vec<Value>, _>>()
            .map_err(|e| format!("記録が壊れている: {e}"))?;
        if end < bytes.len() {
            file.set_len(end as u64).map_err(fail)?;
        }
        file.seek(SeekFrom::Start(end as u64)).map_err(fail)?;
        Ok(Record {
            file,
            rows,
            _lock: lock,
        })
    }

    /// その製品の台本で、使い終わった段の数。
    pub fn used_steps(&self, product: &str) -> usize {
        self.rows
            .iter()
            .filter(|row| row["product"] == product && row["step"].is_u64())
            .count()
    }

    /// 1行を足し、ディスクに同期する。通し番号と時刻は、ここで付ける。
    pub fn append(mut self, mut row: Map<String, Value>) -> Result<(), String> {
        row.insert("seq".into(), (self.rows.len() + 1).into());
        row.insert("at".into(), rfc3339(SystemTime::now()).into());
        let mut line = Value::Object(row).to_string();
        line.push('\n');
        self.file
            .write_all(line.as_bytes())
            .and_then(|()| self.file.sync_data())
            .map_err(|e| format!("記録に書けない: {e}"))
    }
}

/// UTCのRFC 3339形式（ミリ秒まで）。
fn rfc3339(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = since.as_secs();
    // 0000年3月1日から数えた日付を、400年の周期（146097日）で年月日に直す。
    let days = secs / 86_400 + 719_468;
    let era = days / 146_097;
    let doe = days % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = era * 400 + yoe + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60,
        since.subsec_millis()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn time_is_rfc3339_with_milliseconds() {
        let at = |ms| rfc3339(UNIX_EPOCH + Duration::from_millis(ms));
        assert_eq!(at(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(at(951_827_696_007), "2000-02-29T12:34:56.007Z");
        assert_eq!(at(1_900_000_000_999), "2030-03-17T17:46:40.999Z");
        assert_eq!(at(4_107_542_399_000), "2100-02-28T23:59:59.000Z");
        assert_eq!(at(4_107_542_400_000), "2100-03-01T00:00:00.000Z");
    }
}
