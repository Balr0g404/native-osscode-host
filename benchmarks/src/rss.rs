//! Resident set size (RSS) measurement for a running process (docs/PLAN.md §22,
//! §33). No dependency is added for this — each OS is read the way its own
//! tooling already exposes it, shelled out to rather than linked against,
//! matching the rest of the workspace's zero-dependency-beyond-serde stance.

use native_osscode_platform::Os;
use std::process::Command;

/// Kibibytes of resident memory `pid` currently occupies, or `None` if it
/// could not be determined (process already exited, tool unavailable, ...).
///
/// Only the Linux path (`/proc/<pid>/status`) has actually been run; the
/// macOS (`ps`) and Windows (`Get-Process`) paths are implemented but
/// unverified — docs/PLAN.md §7's "declare Tested only once covered by CI"
/// applies here as much as to a runtime.
pub fn read_rss_kb(os: Os, pid: u32) -> Option<u64> {
    match os {
        Os::Linux => {
            let contents = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
            parse_proc_status_vmrss_kb(&contents)
        }
        Os::MacOs => {
            let output = Command::new("ps")
                .args(["-o", "rss=", "-p", &pid.to_string()])
                .output()
                .ok()?;
            String::from_utf8_lossy(&output.stdout).trim().parse().ok()
        }
        Os::Windows => {
            let output = Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-Command",
                    &format!("(Get-Process -Id {pid}).WorkingSet64 / 1024"),
                ])
                .output()
                .ok()?;
            String::from_utf8_lossy(&output.stdout)
                .trim()
                .parse::<f64>()
                .ok()
                .map(|kb| kb as u64)
        }
    }
}

/// Extracts the `VmRSS:` value (in kB) from the contents of a Linux
/// `/proc/<pid>/status` file.
fn parse_proc_status_vmrss_kb(status: &str) -> Option<u64> {
    let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
    let value = line.trim_start_matches("VmRSS:").trim();
    let value = value.strip_suffix("kB").unwrap_or(value).trim();
    value.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::parse_proc_status_vmrss_kb;

    #[test]
    fn parses_vmrss_line_from_proc_status() {
        let status = "Name:\tnode\nVmPeak:\t   45000 kB\nVmRSS:\t   32456 kB\nThreads:\t7\n";
        assert_eq!(parse_proc_status_vmrss_kb(status), Some(32456));
    }

    #[test]
    fn missing_vmrss_line_is_none() {
        assert_eq!(parse_proc_status_vmrss_kb("Name:\tnode\n"), None);
    }
}
