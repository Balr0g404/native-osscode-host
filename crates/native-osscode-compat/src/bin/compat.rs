//! `compat [--json] [--vscode-version X.Y.Z] <extension folder or .vsix>...`
//!
//! Prints the compatibility report of each extension with native-osscode-host
//! as it is today (docs/PLAN.md §13). Exit status 0 once every extension was
//! analyzed, 2 on bad usage or when one cannot be analyzed.

use native_osscode_compat::report::{analyze, analyze_vsix, CompatibilityReport, HostSupport};
use native_osscode_manifest::ProductVersion;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str =
    "usage: compat [--json] [--vscode-version X.Y.Z] <extension folder or .vsix>...";

fn main() -> ExitCode {
    let mut json = false;
    let mut host = HostSupport::current();
    let mut paths = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--vscode-version" => {
                let Some(version) = args.next().as_deref().and_then(ProductVersion::parse) else {
                    eprintln!("--vscode-version needs a version such as 1.90.0\n{USAGE}");
                    return ExitCode::from(2);
                };
                host.product = Some(version);
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            _ => paths.push(arg),
        }
    }
    if paths.is_empty() {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    }

    let mut reports: Vec<CompatibilityReport> = Vec::new();
    for path in &paths {
        let path = Path::new(path);
        let is_vsix = path
            .extension()
            .is_some_and(|extension| extension == "vsix");
        let result = if is_vsix {
            analyze_vsix(path, &host)
        } else {
            analyze(path, &host)
        };
        match result {
            Ok(report) => reports.push(report),
            Err(error) => {
                eprintln!("{}: {error}", path.display());
                return ExitCode::from(2);
            }
        }
    }
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&reports).expect("reports serialize")
        );
    } else {
        let texts: Vec<String> = reports.iter().map(CompatibilityReport::to_text).collect();
        print!("{}", texts.join("\n"));
    }
    ExitCode::SUCCESS
}
