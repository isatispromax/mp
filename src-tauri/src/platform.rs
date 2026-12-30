//! 小型跨平台运行时原语：进程存活检测与内核进程守护。
//!
//! macOS 上内核由 `run-core-user.sh` 放进独立进程组，TUN 内核由特权助手
//! 看护；Windows 上没有 shell 包装脚本，普通内核通过 Job Object 的
//! `KILL_ON_JOB_CLOSE` 保证应用退出（包括崩溃）时子进程一起结束。

/// 判断 PID 对应的进程是否仍然存活。
pub fn process_alive(pid: u32) -> bool {
    #[cfg(target_os = "macos")]
    {
        let result = unsafe { libc::kill(pid as i32, 0) };
        if result == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(target_os = "windows")]
    {
        crate::winhelper::process_alive(pid)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = pid;
        false
    }
}

/// 内核子进程的额外生命周期约束。
///
/// Windows 上持有 Job Object 句柄；句柄关闭时系统结束作业里的所有进程。
/// 其他平台为空操作，由进程组或特权助手负责清理。
pub struct ProcessGuard {
    #[cfg(target_os = "windows")]
    job: crate::winhelper::Job,
}

impl ProcessGuard {
    /// 把刚启动的子进程放入 Job Object。失败时调用方负责结束子进程。
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    pub fn assign(child: &std::process::Child) -> Result<Self, String> {
        #[cfg(target_os = "windows")]
        {
            let job = crate::winhelper::Job::new_kill_on_close()?;
            job.assign(child)?;
            Ok(Self { job })
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = child;
            Ok(Self {})
        }
    }

    /// 立即结束作业中的所有进程。关闭句柄也会触发同样的清理。
    pub fn terminate(&self) {
        #[cfg(target_os = "windows")]
        self.job.terminate();
    }
}
