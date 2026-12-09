//! M5 (docs/PLAN.md §29): request timeouts and cancellation against real
//! runtimes, using fixtures/slow-command.

use futures::executor::block_on;
use futures::future::{self, Either};
use native_osscode_core::{HostError, DEFAULT_REQUEST_TIMEOUT};
use native_osscode_platform::NativePlatform;
use native_osscode_protocol::{HostMessage, RequestId, RuntimeMessage};
use native_osscode_runtime::{ExtensionRuntime, RuntimeSession, DEFAULT_SHUTDOWN_GRACE};
use native_osscode_testkit::{
    deno_runtime, fixture_dir, launch_fixture_with_runtime, node_runtime,
};
use std::io;
use std::time::{Duration, Instant};

fn hanging_command_times_out_and_runtime_stays_usable(runtime: &dyn ExtensionRuntime) {
    let mut host = launch_fixture_with_runtime(runtime, "slow-command").expect("launch");
    host.activate().expect("activate");

    host.set_request_timeout(Duration::from_millis(200));
    match host.execute_command("slowCommand.hang") {
        Err(HostError::Timeout { .. }) => {}
        other => panic!("{}: expected a timeout, got {other:?}", runtime.kind()),
    }

    host.set_request_timeout(DEFAULT_REQUEST_TIMEOUT);
    host.execute_command("slowCommand.fast")
        .expect("runtime still answers after a timed-out request");
    let (status, _editor) = host.shutdown().expect("shutdown");
    assert!(status.expect("exit status").success());
}

/// Next response (notifications skipped), or `None` if nothing arrives
/// within `timeout`.
fn next_response(session: &mut RuntimeSession, timeout: Duration) -> Option<RuntimeMessage> {
    loop {
        match session.recv_timeout(timeout) {
            Ok(Some(message)) if message.response_to().is_some() => return Some(message),
            Ok(Some(_notification)) => {}
            Ok(None) => panic!("runtime exited"),
            Err(error) if error.kind() == io::ErrorKind::TimedOut => return None,
            Err(error) => panic!("{error}"),
        }
    }
}

fn cancelled_request_never_gets_a_response(runtime: &dyn ExtensionRuntime) {
    let mut session = runtime
        .launch(&NativePlatform, &fixture_dir("slow-command"))
        .expect("launch");
    let wait = Duration::from_secs(10);

    session
        .send(&HostMessage::Activate { id: RequestId(1) })
        .unwrap();
    assert_eq!(
        next_response(&mut session, wait),
        Some(RuntimeMessage::Activated { id: RequestId(1) })
    );

    // Request 2 finishes after 300ms, but is cancelled right away.
    session
        .send(&HostMessage::ExecuteCommand {
            id: RequestId(2),
            command: "slowCommand.wait".into(),
            arguments: Vec::new(),
        })
        .unwrap();
    session
        .send(&HostMessage::Cancel { id: RequestId(2) })
        .unwrap();
    session
        .send(&HostMessage::ExecuteCommand {
            id: RequestId(3),
            command: "slowCommand.fast".into(),
            arguments: Vec::new(),
        })
        .unwrap();

    assert_eq!(
        next_response(&mut session, wait),
        Some(RuntimeMessage::CommandExecuted {
            id: RequestId(3),
            result: None
        })
    );
    // Well past request 2's 300ms: its response must have been suppressed.
    assert_eq!(
        next_response(&mut session, Duration::from_secs(1)),
        None,
        "{}: cancelled request 2 was still answered",
        runtime.kind()
    );

    let status = session.shutdown(DEFAULT_SHUTDOWN_GRACE).expect("shutdown");
    assert!(status.expect("exit status").success());
}

fn concurrent_commands_do_not_wait_for_each_other(runtime: &dyn ExtensionRuntime) {
    let mut test_host = launch_fixture_with_runtime(runtime, "slow-command").expect("launch");
    test_host.activate().expect("activate");
    let host = test_host.host();

    let started = Instant::now();
    let slow = Box::pin(host.execute_command("slowCommand.long"));
    let fast = Box::pin(host.execute_command("slowCommand.fast"));
    let slow = match block_on(future::select(slow, fast)) {
        Either::Right((fast, slow)) => {
            fast.expect("fast command");
            slow
        }
        Either::Left((slow, _)) => panic!("{}: slow finished first: {slow:?}", runtime.kind()),
    };
    // The slow command takes 2s; a generous bound for slow CI runners.
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "{}: fast command waited for the slow one",
        runtime.kind()
    );
    block_on(slow).expect("slow command still completes");

    let (status, _editor) = test_host.shutdown().expect("shutdown");
    assert!(status.expect("exit status").success());
}

#[test]
fn node_concurrent_commands_do_not_wait_for_each_other() {
    concurrent_commands_do_not_wait_for_each_other(&node_runtime());
}

#[test]
fn deno_concurrent_commands_do_not_wait_for_each_other() {
    native_osscode_testkit::require!(Deno);
    concurrent_commands_do_not_wait_for_each_other(&deno_runtime());
}

#[test]
fn node_hanging_command_times_out_and_runtime_stays_usable() {
    hanging_command_times_out_and_runtime_stays_usable(&node_runtime());
}

#[test]
fn deno_hanging_command_times_out_and_runtime_stays_usable() {
    native_osscode_testkit::require!(Deno);
    hanging_command_times_out_and_runtime_stays_usable(&deno_runtime());
}

#[test]
fn node_cancelled_request_never_gets_a_response() {
    cancelled_request_never_gets_a_response(&node_runtime());
}

#[test]
fn deno_cancelled_request_never_gets_a_response() {
    native_osscode_testkit::require!(Deno);
    cancelled_request_never_gets_a_response(&deno_runtime());
}
