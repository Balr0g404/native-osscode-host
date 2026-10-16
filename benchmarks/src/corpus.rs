//! Runs real extensions and says how far the host gets with each.
//!
//! ```text
//! cargo run -p native-osscode-benchmarks --bin corpus --release -- \
//!     <folder of .vsix files> [--json report.json] [--timeout 30] [--only text]
//! ```
//!
//! For every package: the compatibility analysis (status, API coverage,
//! blockers), then the extension is installed in a scratch folder, started
//! under Node, activated (its own events first, then by force) and left
//! running for a moment. What the extension did is counted: commands it
//! registered, errors it showed, memory its runtime holds. Nothing here
//! judges an extension that needs a real project or a display; it tells
//! whether the host gets it started, and what it asks for that the host
//! does not give.
//!
//! `script/fetch-corpus.py` downloads a list of popular extensions from
//! Open VSX into such a folder.

mod rss;

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use native_osscode_api::workspace::Uri;
use native_osscode_api::MessageSeverity;
use native_osscode_compat::report::{analyze_vsix, HostSupport};
use native_osscode_core::ExtensionHost;
use native_osscode_manifest::ActivationEvent;
use native_osscode_platform::{NativePlatform, Os};
use native_osscode_testkit::{node_runtime, TestHost};
use native_osscode_vsix::{IfInstalled, Installer, Vsix};
use serde_json::{json, Value};

/// How long an extension is left running after it activated, to let its
/// asynchronous errors show.
const SETTLE: Duration = Duration::from_millis(2000);

struct Options {
    folder: PathBuf,
    json: Option<PathBuf>,
    timeout: Duration,
    only: Option<String>,
}

fn options() -> Options {
    let mut folder = None;
    let mut json = None;
    let mut timeout = Duration::from_secs(30);
    let mut only = None;
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--json" => json = arguments.next().map(PathBuf::from),
            "--timeout" => {
                timeout =
                    Duration::from_secs(arguments.next().and_then(|n| n.parse().ok()).unwrap_or(30))
            }
            "--only" => only = arguments.next(),
            other => folder = Some(PathBuf::from(other)),
        }
    }
    let Some(folder) = folder else {
        eprintln!("usage: corpus <folder of .vsix files> [--json report.json] [--timeout 30] [--only text]");
        std::process::exit(2);
    };
    Options {
        folder,
        json,
        timeout,
        only,
    }
}

fn uri(path: &Path) -> Uri {
    Uri::file(&path.to_string_lossy(), cfg!(windows))
}

/// What happened when the extension was started.
struct Run {
    activation: String,
    activated_by: String,
    activation_ms: u128,
    commands: usize,
    errors: Vec<String>,
    rss_kb: Option<u64>,
}

fn run(vsix: &Path, scratch: &Path, timeout: Duration) -> Result<Run, String> {
    let installed = Installer::new(scratch.join("extensions"))
        .install(
            &Vsix::open(vsix).map_err(|error| format!("open: {error}"))?,
            IfInstalled::Replace,
        )
        .map_err(|error| format!("install: {error}"))?;
    let (host, notifications) =
        ExtensionHost::launch(&node_runtime(), &NativePlatform, &installed.location)
            .map_err(|error| format!("launch: {error}"))?;
    let mut host = TestHost::new(host, notifications);
    host.set_request_timeout(timeout);
    let workspace = scratch.join("workspace");
    std::fs::create_dir_all(&workspace).map_err(|error| error.to_string())?;
    host.set_workspace_folders(vec![(uri(&workspace), "work".into())])
        .map_err(|error| format!("workspace: {error}"))?;

    let started = Instant::now();
    let mut activated_by = String::from("-");
    let mut outcome = String::from("ok");
    for (name, event) in [
        ("*", ActivationEvent::Startup),
        ("onStartupFinished", ActivationEvent::OnStartupFinished),
    ] {
        match host.fire_activation(&event) {
            Ok(true) => {
                activated_by = name.to_string();
                break;
            }
            Ok(false) => {}
            Err(error) => {
                activated_by = name.to_string();
                outcome = format!("error: {error}");
                break;
            }
        }
    }
    if activated_by == "-" {
        // Its own events need an editor and a project; force it, to see
        // whether the code starts at all.
        activated_by = "forced".to_string();
        if let Err(error) = host.activate() {
            outcome = format!("error: {error}");
        }
    }
    let activation_ms = started.elapsed().as_millis();
    host.wait_until(SETTLE, |_| false);
    let errors = host
        .editor()
        .messages()
        .into_iter()
        .filter(|(severity, _)| *severity == MessageSeverity::Error)
        .map(|(_, message)| message.lines().next().unwrap_or_default().to_string())
        .collect();
    let rss_kb = host
        .pid()
        .and_then(|pid| rss::read_rss_kb(Os::current(), pid));
    let commands = host.editor().commands().len();
    host.shutdown().ok();
    Ok(Run {
        activation: outcome,
        activated_by,
        activation_ms,
        commands,
        errors,
        rss_kb,
    })
}

fn main() {
    let options = options();
    let mut packages: Vec<PathBuf> = std::fs::read_dir(&options.folder)
        .unwrap_or_else(|error| panic!("{}: {error}", options.folder.display()))
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "vsix")
        })
        .filter(|path| {
            options.only.as_ref().is_none_or(|text| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().contains(text.as_str()))
            })
        })
        .collect();
    packages.sort();

    let support = HostSupport::current();
    let mut rows: Vec<Value> = Vec::new();
    println!(
        "| extension | status | API | blockers | start | ms | cmds | errors | MB |\n|---|---|---|---|---|---|---|---|---|"
    );
    for package in &packages {
        let name = package.file_name().unwrap().to_string_lossy().to_string();
        let report = match analyze_vsix(package, &support) {
            Ok(report) => report,
            Err(error) => {
                println!("| {name} | cannot be analyzed: {error} | | | | | | | |");
                rows.push(json!({ "package": name, "error": error.to_string() }));
                continue;
            }
        };
        let scratch = std::env::temp_dir().join(format!(
            "native-osscode-corpus-{}-{}",
            std::process::id(),
            rows.len()
        ));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).unwrap();
        let ran = if report.extension_type == "declarative" {
            Err("declarative: nothing to run".to_string())
        } else {
            std::panic::catch_unwind(AssertUnwindSafe(|| run(package, &scratch, options.timeout)))
                .unwrap_or_else(|_| Err("the host panicked".to_string()))
        };
        let _ = std::fs::remove_dir_all(&scratch);

        let coverage = format!(
            "{}/{}",
            report.api_coverage.supported, report.api_coverage.total
        );
        let blockers = report.blockers.len();
        let status = format!("{:?}", report.status);
        let missing: Vec<&str> = report
            .api_coverage
            .apis
            .iter()
            .filter(|api| !api.supported)
            .map(|api| api.path.as_str())
            .collect();
        match &ran {
            Ok(run) => println!(
                "| {} | {} | {} | {} | {} ({}) | {} | {} | {} | {} |",
                report.id,
                status,
                coverage,
                blockers,
                run.activation,
                run.activated_by,
                run.activation_ms,
                run.commands,
                run.errors.len(),
                run.rss_kb.map_or("-".into(), |kb| (kb / 1024).to_string()),
            ),
            Err(reason) => println!(
                "| {} | {} | {} | {} | {} | | | | |",
                report.id, status, coverage, blockers, reason
            ),
        }
        rows.push(json!({
            "package": name,
            "id": report.id,
            "version": report.version,
            "type": report.extension_type,
            "status": status,
            "coverage": { "supported": report.api_coverage.supported, "total": report.api_coverage.total },
            "missing_apis": missing,
            "blockers": report.blockers.iter().map(|b| b.description.clone()).collect::<Vec<_>>(),
            "run": match &ran {
                Ok(run) => json!({
                    "activation": run.activation,
                    "activated_by": run.activated_by,
                    "activation_ms": run.activation_ms,
                    "commands": run.commands,
                    "errors": run.errors,
                    "rss_kb": run.rss_kb,
                }),
                Err(reason) => json!({ "not_run": reason }),
            },
        }));
    }

    let total = rows.len();
    let ran: Vec<&Value> = rows
        .iter()
        .filter(|row| row["run"].get("activation").is_some())
        .collect();
    let started = ran
        .iter()
        .filter(|row| row["run"]["activation"] == "ok")
        .count();
    let quiet = ran
        .iter()
        .filter(|row| {
            row["run"]["activation"] == "ok"
                && row["run"]["errors"].as_array().is_some_and(Vec::is_empty)
        })
        .count();
    println!(
        "\n{total} packages; {} started; {started} activated; {quiet} activated without an error shown",
        ran.len()
    );
    let mut missing: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for row in &rows {
        for api in row["missing_apis"].as_array().into_iter().flatten() {
            if let Some(api) = api.as_str() {
                *missing.entry(api).or_default() += 1;
            }
        }
    }
    let mut missing: Vec<_> = missing.into_iter().collect();
    missing.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    println!("\nAPIs the extensions use that the host does not provide (extensions using each):");
    for (api, count) in missing.iter().take(25) {
        println!("  {count:>3}  {api}");
    }
    if let Some(path) = &options.json {
        std::fs::write(
            path,
            serde_json::to_string_pretty(&json!({ "extensions": rows })).unwrap(),
        )
        .unwrap();
        println!("\nwritten to {}", path.display());
    }
}
