//! ACZの、画面が使う口を呼ぶ。相手は、このPCの中（`127.0.0.1`）だけで、ほかの宛先は書けない。
//!
//! 鍵とリンクの符号は [`Secret`] に入れ、送る直前にだけ取り出す。誤りの文に、渡したものと返事は入れない。

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// 返事の長さの上限。
const LONGEST: usize = 16 * 1024 * 1024;

/// 残してはいけない文字列。表示も、書き出しもできない。
pub struct Secret(String);

impl Secret {
    /// 短いものは、関係のない所にも当たるので、受けない。
    pub fn new(text: &str) -> Result<Secret, String> {
        let plain = text.len() >= 16 && text.bytes().all(|b| b.is_ascii_graphic());
        let fits = plain && !text.contains(['"', '\\']);
        fits.then(|| Secret(text.to_owned()))
            .ok_or_else(|| "鍵か符号の形が、思っていたものと違う".to_owned())
    }

    /// `text` の中の自分を、`mark` に替える。
    pub fn hide(&self, text: &str, mark: &str) -> String {
        text.replace(&self.0, mark)
    }

    pub fn is_in(&self, bytes: &[u8]) -> bool {
        let own = self.0.as_bytes();
        bytes.windows(own.len()).any(|part| part == own)
    }
}

/// 返事。
#[derive(Debug, PartialEq)]
pub struct Answer {
    pub status: u16,
    pub body: Value,
}

/// 待ち受けの番号と、待つ上限。
#[derive(Clone, Copy)]
pub struct Port {
    pub number: u16,
    pub limit: Duration,
}

impl Port {
    pub fn call(
        self,
        key: Option<&Secret>,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Answer, String> {
        let failed = |why: String| format!("{method} {path}: {why}");
        let fits = |text: &str| text.bytes().all(|b| b.is_ascii_graphic());
        if !path.starts_with('/') || !fits(path) || !fits(method) {
            return Err("口の書き方の誤り".into());
        }
        let body = body.map(Value::to_string).unwrap_or_default();
        let key = key.map(|key| format!("Authorization: Bearer {}\r\n", key.0));
        let text = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n{}\r\n{body}",
            self.number,
            body.len(),
            key.unwrap_or_default(),
        );
        parse(&self.send(text.as_bytes()).map_err(failed)?).map_err(failed)
    }

    /// リンクの符号を、鍵に替える。返事の鍵は、印に替えて返す。
    pub fn exchange(self, code: &Secret, name: &str) -> Result<(Answer, Secret), String> {
        let body = json!({"code": code.0, "name": name});
        let mut answer = self.call(None, "POST", "/api/v1/browsers", Some(&body))?;
        let key = answer.body["key"].as_str().map(Secret::new);
        let key = key.ok_or_else(|| format!("鍵を受け取れない（{}）", answer.status))??;
        answer.body["key"] = json!("<鍵>");
        Ok((answer, key))
    }

    /// 相手が閉じるまでの、返事の全部。
    fn send(self, text: &[u8]) -> Result<Vec<u8>, String> {
        let end = Instant::now() + self.limit;
        let left = || {
            let left = end.saturating_duration_since(Instant::now());
            (!left.is_zero()).then_some(left).ok_or("時間切れ")
        };
        let to = SocketAddr::from((Ipv4Addr::LOCALHOST, self.number));
        let mut stream =
            TcpStream::connect_timeout(&to, left()?).map_err(|e| told("つながらない", &e))?;
        let set = stream.set_write_timeout(Some(left()?));
        set.and_then(|()| stream.write_all(text))
            .map_err(|e| told("送れない", &e))?;
        let (mut answer, mut part) = (Vec::new(), vec![0; 64 * 1024]);
        loop {
            // 少しずつ届き続けても、上限を過ぎたら止める。
            let set = stream.set_read_timeout(Some(left()?));
            let size = set.and_then(|()| stream.read(&mut part));
            match size.map_err(|e| told("返事を読めない", &e))? {
                0 => return Ok(answer),
                size if answer.len() + size > LONGEST => return Err("返事が長すぎる".into()),
                size => answer.extend_from_slice(&part[..size]),
            }
        }
    }
}

/// 誤りの種類と、OSの番号。種類が決まっていない誤りは、番号がないと、相手が落ちたのかPCの都合かが分からない。
fn told(what: &str, e: &std::io::Error) -> String {
    let number = e.raw_os_error().map(|n| format!("（OSの番号 {n}）"));
    format!("{what}: {}{}", e.kind(), number.unwrap_or_default())
}

/// 返事を読み解く。長さが合わなければ、途中で切れたものとして断る。
fn parse(answer: &[u8]) -> Result<Answer, String> {
    let split = answer.windows(4).position(|four| four == b"\r\n\r\n");
    let split = split.ok_or("返事が、途中で切れている")?;
    let head = String::from_utf8_lossy(&answer[..split]);
    let mut lines = head.split("\r\n");
    let status = lines.next().and_then(|line| line.split(' ').nth(1));
    let status = status.and_then(|status| status.parse().ok());
    let status = status.ok_or("返事の始まりを読めない")?;
    let length = lines.filter_map(|line| line.split_once(':'));
    let mut length = length.filter(|(name, _)| name.eq_ignore_ascii_case("content-length"));
    let length = length.next().and_then(|(_, n)| n.trim().parse().ok());
    let body = &answer[split + 4..];
    if length != Some(body.len()) {
        return Err(format!("返事の長さが、書いてあるものと違う（{status}）"));
    }
    let body = serde_json::from_slice(body);
    let body = body.map_err(|_| format!("返事がJSONでない（{status}）"))?;
    Ok(Answer { status, body })
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    /// 誤りの文に、OSの番号が残る。
    #[test]
    fn a_failure_keeps_the_number_of_the_system() {
        let e = std::io::Error::from_raw_os_error(10055);
        assert!(told("つながらない", &e).ends_with("（OSの番号 10055）"));
        assert_eq!(
            told("送れない", &std::io::ErrorKind::TimedOut.into()),
            "送れない: timed out"
        );
    }

    const KEY: &str = "kakuu-no-kagi-0123456789";

    /// `answer` を返して閉じる相手。届いたものも返す。
    fn meet<T>(answer: &str, wait: Duration, run: impl FnOnce(Port) -> T) -> (T, String) {
        let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let number = server.local_addr().unwrap().port();
        let answer = answer.to_owned();
        let served = thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut part = [0; 4096];
            let size = stream.read(&mut part).unwrap();
            thread::sleep(wait);
            let _ = stream.write_all(answer.as_bytes());
            String::from_utf8_lossy(&part[..size]).into_owned()
        });
        let limit = Duration::from_millis(1500);
        let result = run(Port { number, limit });
        (result, served.join().unwrap())
    }

    fn answer(body: &str) -> String {
        let length = body.len();
        format!("HTTP/1.1 409 Conflict\r\ncontent-length: {length}\r\n\r\n{body}")
    }

    #[test]
    fn a_call_carries_the_key_and_reads_the_whole_answer() {
        let key = Secret::new(KEY).unwrap();
        let body = json!({"text": "架空"});
        let (got, sent) = meet(&answer(r#"{"a":1}"#), Duration::ZERO, |port| {
            port.call(Some(&key), "POST", "/x", Some(&body))
        });
        let body = json!({"a": 1});
        assert_eq!(got, Ok(Answer { status: 409, body }));
        assert!(sent.starts_with("POST /x HTTP/1.1\r\nHost: 127.0.0.1:"));
        assert!(
            sent.contains(&format!("Bearer {KEY}\r\n")) && sent.ends_with(r#"{"text":"架空"}"#)
        );
    }

    /// 途中で切れた返事、返らない相手、宛先を変える書き方は、誤りにする。
    #[test]
    fn a_broken_answer_is_an_error() {
        let whole = answer(r#"{"a":1}"#);
        let get = |port: Port| port.call(None, "GET", "/x", None).unwrap_err();
        let why = |text: &str, wait| meet(text, wait, get).0;
        assert!(why(&whole[..whole.len() - 1], Duration::ZERO).contains("長さ"));
        assert!(why(&whole[..20], Duration::ZERO).contains("途中で切れて"));
        assert!(why(&answer("<html>"), Duration::ZERO).contains("JSONでない"));
        let late = why(&whole, Duration::from_millis(1800));
        assert!(
            late.contains("返事を読めない") || late.contains("時間切れ"),
            "{late}"
        );
        let limit = Duration::from_millis(10);
        let port = Port { number: 1, limit };
        for path in ["http://example.invalid/", "/x HTTP/1.1\r\nHost: a", ""] {
            let found = port.call(None, "GET", path, None);
            assert!(found.unwrap_err().contains("書き方"), "{path}");
        }
    }

    /// 鍵も符号も、返事と誤りの文に出ない。
    #[test]
    fn the_key_never_comes_out() {
        let code = Secret::new("kakuu-no-fugou-9876543210").unwrap();
        let given = answer(&json!({"key": KEY, "name": "架空"}).to_string());
        let (got, sent) = meet(&given, Duration::ZERO, |port| port.exchange(&code, "架空"));
        let (told, key) = got.ok().unwrap();
        assert_eq!(told.body, json!({"key": "<鍵>", "name": "架空"}));
        assert!(code.is_in(sent.as_bytes()) && key.is_in(KEY.as_bytes()));
        assert!(!key.is_in(sent.as_bytes()));
        assert_eq!(key.hide(&format!("a{KEY}b"), "<鍵>"), "a<鍵>b");
        let broken = &given[..given.len() - 1];
        let (got, _) = meet(broken, Duration::ZERO, |port| port.exchange(&code, "架空"));
        let why = got.err().unwrap();
        assert!(
            !key.is_in(why.as_bytes()) && !code.is_in(why.as_bytes()),
            "{why}"
        );
        assert!(Secret::new("short").is_err());
    }
}
