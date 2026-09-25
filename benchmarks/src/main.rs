//! Startup/RAM comparison between the Node and Deno runtimes (PLAN.md §29
//! M4, §33): launches `fixtures/hello-world` under each, times launch to
//! activation, and reads the child process's RSS right after activation.
//! This only measures — PLAN.md §38: no optimization without measurement,
//! and these numbers are the first measurement, not a target.
//!
//! Run with: `cargo run -p native-osscode-benchmarks --bin compare`

mod rss;

use native_osscode_platform::Os;
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{deno_runtime, launch_fixture_with_runtime, node_runtime};
use std::time::{Duration, Instant};

struct Measurement {
    runtime: String,
    startup: Duration,
    rss_kb: Option<u64>,
}

fn measure(runtime: &dyn ExtensionRuntime) -> Measurement {
    let started = Instant::now();
    let mut host = launch_fixture_with_runtime(runtime, "hello-world")
        .unwrap_or_else(|error| panic!("launch {}: {error}", runtime.kind()));
    host.activate()
        .unwrap_or_else(|error| panic!("activate under {}: {error}", runtime.kind()));
    let startup = started.elapsed();

    let pid = host.session().pid().expect("local process");
    let rss_kb = rss::read_rss_kb(Os::current(), pid);

    host.shutdown()
        .unwrap_or_else(|error| panic!("shutdown {}: {error}", runtime.kind()));

    Measurement {
        runtime: runtime.kind().to_string(),
        startup,
        rss_kb,
    }
}

fn main() {
    let os = Os::current();
    println!("native-osscode-host benchmarks — {os:?}");
    println!(
        "launching fixtures/hello-world under each runtime, timing launch -> activated, \
         reading RSS right after\n"
    );

    let measurements = [measure(&node_runtime()), measure(&deno_runtime())];

    println!("{:<8} {:>12} {:>12}", "runtime", "startup", "rss");
    for measurement in &measurements {
        let rss = measurement
            .rss_kb
            .map(|kb| format!("{kb} kB"))
            .unwrap_or_else(|| "n/a".to_string());
        println!(
            "{:<8} {:>10.1?} {:>12}",
            measurement.runtime, measurement.startup, rss
        );
    }
}
