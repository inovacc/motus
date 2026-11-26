//! Stopping a process together with everything it started. Killing only the direct child would
//! leave Cargo (and its rustc children) running after a Ctrl+C.

use std::process::{Command, Stdio};

/// Kill `pid` and its descendants. Windows has no process groups to signal, so this is
/// `taskkill /T /F`.
///
/// Deviation: the original had a branch for other systems (`pkill`, `kill`); Motus is Windows
/// only, so it is not ported.
pub fn kill_tree(pid: u32) -> std::io::Result<()> {
    let status = Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "taskkill /PID {pid} /T exited with {:?}",
            status.code()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn child_of(pid: u32) -> Option<u32> {
        let out = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!(
                    "(Get-CimInstance Win32_Process -Filter 'ParentProcessId={pid}' | Select-Object -First 1).ProcessId"
                ),
            ])
            .output()
            .ok()?;
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    }

    fn alive(pid: u32) -> bool {
        let out = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .expect("tasklist");
        String::from_utf8_lossy(&out.stdout).contains(&pid.to_string())
    }

    /// cmd.exe starts ping; killing the tree of cmd must take ping with it.
    #[test]
    fn kill_tree_takes_the_grandchild_too() {
        let mut cmd = Command::new("cmd")
            .args(["/C", "ping -n 120 127.0.0.1 > nul"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("cmd");
        let pid = cmd.id();
        let mut grandchild = None;
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(100));
            grandchild = child_of(pid);
            if grandchild.is_some() {
                break;
            }
        }
        let ping = grandchild.expect("ping started under cmd");
        assert!(alive(ping));

        kill_tree(pid).expect("taskkill");
        let _ = cmd.wait();
        let mut gone = false;
        for _ in 0..50 {
            if !alive(ping) {
                gone = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(gone, "ping {ping} survived the tree kill");
    }
}
