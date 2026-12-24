//! 呼び出し1つ分のプロセス。孫まで漏れなく数え、まとめて止める。
//!
//! 起動役（`runner launch`）を起動し、ジョブに入れてから、中継役を起動させる。先に中継役を起動して
//! 後からジョブに入れると、その間に生まれた子を数え漏らす。

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// 中継役を起動できなかったときの、起動役の終了コード。
const NOT_LAUNCHED: i32 = 96;
/// 起動役への合図。後の方は、続きを標準入力として渡す。
const GO: u8 = b'\n';
const GO_WITH: u8 = b'<';
const PAUSE: Duration = Duration::from_millis(5);

pub struct Process {
    child: Child,
    job: job::Job,
}

impl Process {
    /// 出力は捨てる。返事は、中継役の記録から読む。`stdin` は、標準入力に渡す短い文字列。
    pub fn start(
        launcher: &Path,
        exe: &Path,
        args: &[String],
        env: &BTreeMap<String, OsString>,
        folder: &Path,
        stdin: Option<&str>,
    ) -> Result<Process, String> {
        let job = job::Job::new()?;
        let child = Command::new(launcher)
            .arg("launch")
            .arg(exe)
            .args(args)
            .env_clear()
            .envs(env)
            .current_dir(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("起動役を起動できない: {e}"))?;
        let mut process = Process { child, job };
        process.job.add(&process.child)?;
        let mut go = process.child.stdin.take().ok_or("起動役に合図できない")?;
        let sign = [if stdin.is_some() { GO_WITH } else { GO }];
        let given = stdin.unwrap_or_default().as_bytes();
        go.write_all(&[&sign, given].concat())
            .map_err(|e| format!("起動役に合図できない: {e}"))?;
        Ok(process)
    }

    /// 終わっていれば、終了コード。
    pub fn exit(&mut self) -> Result<Option<i32>, String> {
        let failed = |e| format!("終わりを確かめられない: {e}");
        let status = self.child.try_wait().map_err(failed)?;
        match status.map(|status| code(&status)) {
            Some(NOT_LAUNCHED) => Err("中継役を起動できない".into()),
            other => Ok(other),
        }
    }

    /// 終わりを待つ。上限を過ぎたら `None`。
    pub fn wait(&mut self, limit: Duration) -> Result<Option<i32>, String> {
        let end = Instant::now() + limit;
        loop {
            let exit = self.exit()?;
            if exit.is_some() || Instant::now() >= end {
                return Ok(exit);
            }
            thread::sleep(PAUSE);
        }
    }

    /// 製品ごと止め、すべてなくなるまで待つ。
    pub fn kill(&mut self, limit: Duration) -> Result<(), String> {
        let failed = |e| format!("止められない: {e}");
        self.child.kill().map_err(failed)?;
        self.child.wait().map_err(failed)?;
        match self.left(Instant::now() + limit)?.as_slice() {
            [] => Ok(()),
            left => Err(format!("止めても残る: {}", left.join("、"))),
        }
    }

    /// `until` まで待っても残っているプロセス。
    pub fn left(&self, until: Instant) -> Result<Vec<String>, String> {
        loop {
            let ids = self.job.processes()?;
            if ids.is_empty() || Instant::now() >= until {
                return Ok(ids.into_iter().map(name).collect());
            }
            thread::sleep(PAUSE);
        }
    }
}

impl Drop for Process {
    /// 残りは、ジョブを閉じると止まる。
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn code(status: &ExitStatus) -> i32 {
    status.code().unwrap_or(-1)
}

/// 番号だけでは、何が残ったか分からない。
fn name(id: usize) -> String {
    let listed = Command::new("tasklist")
        .args(["/NH", "/FO", "CSV", "/FI", &format!("PID eq {id}")])
        .stdin(Stdio::null())
        .output();
    let text = listed.map_or_else(
        |_| String::new(),
        |o| String::from_utf8_lossy(&o.stdout).into(),
    );
    match text
        .trim()
        .strip_prefix('"')
        .and_then(|t| t.split_once('"'))
    {
        Some((name, _)) => format!("{name}（{id}）"),
        None => id.to_string(),
    }
}

/// 起動役。合図を待ってから起動し、終わりを待って、同じ終了コードで終わる。
pub fn launch(args: &[OsString]) -> i32 {
    let run = || -> Result<i32, String> {
        let (exe, args) = args.split_first().ok_or("実行ファイルがない")?;
        // 合図の前に相手がいなくなったら、起動しない。
        let (mut from, mut sign) = (std::io::stdin(), [0]);
        from.read_exact(&mut sign).map_err(|e| e.to_string())?;
        let given = sign == [GO_WITH];
        let own = job::Own::enter()?;
        let mut child = Command::new(exe)
            .args(args)
            .stdin(if given { Stdio::piped() } else { Stdio::null() })
            .spawn()
            .map_err(|e| e.to_string())?;
        if let Some(mut to) = child.stdin.take() {
            // 読まずに終わる相手には、書けなくてよい。何を読んだかは、中継役が記録する。
            let _ = std::io::copy(&mut from, &mut to);
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        own.leave()?;
        Ok(code(&status))
    };
    run().unwrap_or(NOT_LAUNCHED)
}

#[cfg(windows)]
mod job {
    use std::mem::ManuallyDrop;
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;

    use win32job::{ExtendedLimitInfo, JobError};

    fn failed(e: JobError) -> String {
        format!("プロセスをまとめる仕組みを使えない: {e}")
    }

    fn closing() -> Result<win32job::Job, String> {
        let mut limits = ExtendedLimitInfo::new();
        limits.limit_kill_on_job_close();
        win32job::Job::create_with_limit_info(&limits).map_err(failed)
    }

    /// 進行役が持つジョブ。閉じると、中のものがすべて止まる。
    pub struct Job(win32job::Job);

    impl Job {
        pub fn new() -> Result<Job, String> {
            closing().map(Job)
        }

        pub fn add(&self, child: &Child) -> Result<(), String> {
            let handle = child.as_raw_handle() as isize;
            self.0.assign_process(handle).map_err(failed)
        }

        pub fn processes(&self) -> Result<Vec<usize>, String> {
            self.0.query_process_id_list().map_err(failed)
        }
    }

    /// 起動役が自分で入るジョブ。起動役が強制終了されると、起動したものも止まる。
    pub struct Own(ManuallyDrop<win32job::Job>);

    impl Own {
        pub fn enter() -> Result<Own, String> {
            // 自分が入っているので、閉じると自分も止まる。
            let job = ManuallyDrop::new(closing()?);
            job.assign_current_process().map_err(failed)?;
            Ok(Own(job))
        }

        /// 普通に終わるときは、残った子を止めない。残ったことを、進行役が見つけるため。
        pub fn leave(self) -> Result<(), String> {
            let none = ExtendedLimitInfo::new();
            self.0.set_extended_limit_info(&none).map_err(failed)
        }
    }
}

/// 残ったプロセスを漏れなく数えられないので、いつも誤りを返す。流れは無効になり、合格にならない。
#[cfg(not(windows))]
mod job {
    use std::process::Child;

    pub struct Job;

    impl Job {
        pub fn new() -> Result<Job, String> {
            Ok(Job)
        }

        pub fn add(&self, _: &Child) -> Result<(), String> {
            Ok(())
        }

        pub fn processes(&self) -> Result<Vec<usize>, String> {
            Err("このOSでは、残ったプロセスを確かめられない".into())
        }
    }

    pub struct Own;

    impl Own {
        pub fn enter() -> Result<Own, String> {
            Ok(Own)
        }

        pub fn leave(self) -> Result<(), String> {
            Ok(())
        }
    }
}
