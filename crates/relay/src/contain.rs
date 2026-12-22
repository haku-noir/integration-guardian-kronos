//! 中継役が止められたら、本物も止まるようにする。
//!
//! Windowsでは、中継役自身をジョブに入れてから本物を起動する。子は自動で同じジョブに入るので
//! 隙間がなく、中継役が強制終了されてジョブが閉じると、本物とその子が止まる。
//!
//! **LinuxとmacOSでは、中継役を強制終了しても、本物は止まらない。**

#[cfg(windows)]
mod imp {
    use std::mem::ManuallyDrop;

    use win32job::{ExtendedLimitInfo, Job};

    /// ジョブは閉じずに持つ。自分が入っているので、閉じると自分も止まる。
    pub struct Contained(ManuallyDrop<Job>);

    impl Contained {
        pub fn new() -> Result<Contained, String> {
            let fail = |e| format!("本物を止める仕組みを作れない: {e}");
            let mut limits = ExtendedLimitInfo::new();
            limits.limit_kill_on_job_close();
            let job = ManuallyDrop::new(Job::create_with_limit_info(&limits).map_err(fail)?);
            job.assign_current_process().map_err(fail)?;
            Ok(Contained(job))
        }

        /// 本物が自分で終わった後は、裏に残した子を止めない。
        pub fn release(self) -> Result<(), String> {
            self.0
                .set_extended_limit_info(&ExtendedLimitInfo::new())
                .map_err(|e| format!("裏に残る子を放せない: {e}"))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    /// 何もしない。中継役を強制終了しても、本物は止まらない。
    pub struct Contained;

    impl Contained {
        pub fn new() -> Result<Contained, String> {
            Ok(Contained)
        }

        pub fn release(self) -> Result<(), String> {
            Ok(())
        }
    }
}

pub use imp::Contained;
