//! Debuggers of extensions (`fixtures/debugging`), under both runtimes.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use native_osscode_api::workspace::Uri;
use native_osscode_api::{Answer, Ask};
use native_osscode_core::{DebugSession, DebugStart, HostError};
use native_osscode_manifest::ActivationEvent;
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{
    deno_runtime, launch_fixture_with_runtime, node_runtime, require, TestHost,
};
use serde_json::{json, Value};

const LONG: Duration = Duration::from_secs(10);

/// A client of the Debug Adapter Protocol, as an editor has one.
struct Dap {
    stream: BufReader<TcpStream>,
    seq: u64,
    events: Vec<Value>,
}

impl Dap {
    fn connect(port: u16) -> Self {
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(LONG)).unwrap();
        Self {
            stream: BufReader::new(stream),
            seq: 0,
            events: Vec::new(),
        }
    }

    /// The next message; `None` once the session is closed.
    fn read(&mut self) -> Option<Value> {
        let mut length = 0;
        loop {
            let mut line = String::new();
            if self.stream.read_line(&mut line).unwrap() == 0 {
                return None;
            }
            if let Some(number) = line.strip_prefix("Content-Length: ") {
                length = number.trim().parse().unwrap();
            } else if line == "\r\n" {
                break;
            }
        }
        let mut body = vec![0; length];
        self.stream.read_exact(&mut body).unwrap();
        Some(serde_json::from_slice(&body).unwrap())
    }

    fn request(&mut self, command: &str, arguments: Value) -> Value {
        self.seq += 1;
        let request = json!({ "type": "request", "seq": self.seq, "command": command, "arguments": arguments });
        let body = request.to_string();
        write!(
            self.stream.get_mut(),
            "Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        loop {
            let message = self.read().expect("the adapter answers");
            if message["type"] == "response" && message["request_seq"] == self.seq {
                assert_eq!(message["success"], true, "{message}");
                return message["body"].clone();
            }
            self.events.push(message);
        }
    }

    fn event(&mut self, name: &str) -> Value {
        if let Some(at) = self.events.iter().position(|each| each["event"] == name) {
            return self.events.remove(at)["body"].clone();
        }
        loop {
            let message = self.read().expect("the event comes");
            if message["event"] == name {
                return message["body"].clone();
            }
            self.events.push(message);
        }
    }

    /// What the adapter was launched with.
    fn launch(&mut self) -> Value {
        self.request("initialize", json!({ "adapterID": "x" }));
        self.request("launch", json!({ "name": "the client's own" }));
        let output = self.event("output")["output"].clone();
        serde_json::from_str(output.as_str().unwrap()).unwrap()
    }
}

fn run(host: &mut TestHost, what: &str, arguments: &[Value]) -> Value {
    let mut all = vec![json!(what)];
    all.extend_from_slice(arguments);
    host.execute_command_returning("debugging.run", all)
        .unwrap()
        .unwrap_or_default()
}

fn heard(host: &mut TestHost) -> Vec<String> {
    serde_json::from_value(run(host, "heard", &[])).unwrap()
}

/// What was heard until `last` was.
fn heard_until(host: &mut TestHost, last: &str) -> Vec<String> {
    let mut all = Vec::new();
    for _ in 0..200 {
        all.extend(heard(host));
        if all.iter().any(|each| each == last) {
            return all;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("never heard {last}: {all:?}");
}

fn start(runtime: &dyn ExtensionRuntime) -> TestHost {
    let mut host = launch_fixture_with_runtime(runtime, "debugging").unwrap();
    let folder = Uri::parse("file:///w").unwrap();
    host.set_workspace_folders(vec![(folder, "work".into())])
        .unwrap();
    let event = ActivationEvent::parse("onDebugResolve:steps");
    assert!(host.fire_activation(&event).unwrap());
    host
}

fn begin(
    host: &mut TestHost,
    kind: &str,
    configuration: Value,
) -> Result<Option<DebugSession>, HostError> {
    let start = DebugStart {
        kind: kind.into(),
        configuration,
        ..DebugStart::default()
    };
    host.call(|host| Box::pin(host.start_debug_session(&start)))
}

fn launch(kind: &str, program: &str) -> Value {
    json!({ "type": kind, "request": "launch", "name": "Mine", "program": program })
}

fn a_session_goes_through_what_the_extension_says(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    let mut configuration = launch("steps", "${workspaceFolder}/${command:pick}${unknown}");
    configuration["args"] = json!(["${workspaceFolderBasename}", 2, { "a": "${pathSeparator}" }]);
    configuration["linux"] = json!({ "here": true });
    configuration["osx"] = json!({ "here": true });
    configuration["windows"] = json!({ "here": true });
    let session = begin(&mut host, "steps", configuration).unwrap().unwrap();
    let root = if cfg!(windows) { "\\w" } else { "/w" };
    let program = format!("{root}/picked for Mine${{unknown}}");
    assert_eq!(
        session.configuration,
        json!({
            "type": "steps",
            "request": "launch",
            "name": "Mine",
            "program": program,
            "seen": program,
            "resolved": "work",
            "args": ["w", 2, { "a": std::path::MAIN_SEPARATOR_STR }],
            "here": true,
        })
    );

    let mut dap = Dap::connect(session.port);
    let launched = dap.launch();
    assert_eq!(launched["command"], "launch");
    assert_eq!(launched["args"]["program"], json!(program));
    assert_eq!(launched["args"]["name"], "Mine");
    assert_eq!(launched["args"]["__sessionId"], json!(session.id));
    // It takes one client.
    assert!(TcpStream::connect(("127.0.0.1", session.port)).is_err());

    let set = json!({ "source": { "path": "/w/a.txt" }, "breakpoints": [{ "line": 3 }, { "line": 9, "condition": "y" }] });
    dap.request("setBreakpoints", set);
    dap.request("configurationDone", json!({}));
    assert_eq!(dap.event("stopped")["reason"], "entry");
    assert_eq!(
        run(&mut host, "breakpoints", &[]),
        json!([["/w/a.txt", 2, null], ["/w/a.txt", 8, "y"]])
    );
    let fewer = json!({ "source": { "path": "/w/a.txt" }, "breakpoints": [{ "line": 3 }] });
    dap.request("setBreakpoints", fewer);

    assert_eq!(run(&mut host, "active", &[])["id"], json!(session.id));
    assert_eq!(
        run(&mut host, "custom", &[json!({ "n": 1 })]),
        json!({ "echo": { "n": 1 } })
    );
    assert_eq!(
        run(&mut host, "custom", &[json!({ "fail": true })]),
        json!({ "error": "asked to fail" })
    );
    run(&mut host, "print", &[json!("hello")]);
    assert_eq!(
        dap.event("output"),
        json!({ "category": "console", "output": "hello\n" })
    );

    dap.request("disconnect", json!({}));
    let heard = heard_until(&mut host, "terminated Mine");
    let expected = [
        "will start steps",
        "started Mine",
        "active Mine",
        "> initialize",
        "< initialize",
        "> launch",
        "< output",
        "custom steps/launched",
        "< launch",
        "breakpoints +2 -0",
        "breakpoints +0 -1",
        "> steps/echo",
        "> disconnect",
        "will stop",
        "active undefined",
        "terminated Mine",
    ];
    // It crosses `launch` on the way: either may be first.
    assert!(heard.iter().any(|one| one == "< initialized"), "{heard:#?}");
    let mut rest = heard.iter();
    for each in expected {
        assert!(
            rest.any(|one| one.starts_with(each)),
            "{each} is missing: {heard:#?}"
        );
    }
    assert_eq!(run(&mut host, "active", &[]), Value::Null);
}

fn adapters_run_inside_the_extension_or_behind_a_port(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    for kind in ["inline", "server"] {
        let session = begin(&mut host, kind, launch(kind, "a")).unwrap().unwrap();
        let mut dap = Dap::connect(session.port);
        assert_eq!(dap.launch()["args"]["program"], "a", "{kind}");
        heard(&mut host);
        // `stopDebugging` asks the adapter, and the client hears of the end.
        run(&mut host, "stop", &[]);
        dap.event("terminated");
        while dap.read().is_some() {}
        let heard = heard_until(&mut host, "terminated Mine");
        assert!(heard.contains(&"> terminate".into()), "{kind}: {heard:?}");
        assert_eq!(
            heard.contains(&"inline disposed".into()),
            kind == "inline",
            "{heard:?}"
        );
    }
}

fn a_session_that_cannot_start_says_why(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    let mut cancelled = launch("steps", "${command:pick}");
    cancelled["cancel"] = json!(true);
    assert_eq!(begin(&mut host, "steps", cancelled).unwrap(), None);
    let mut early = launch("steps", "a");
    early["cancel"] = json!("early");
    assert_eq!(begin(&mut host, "steps", early).unwrap(), None);

    for (kind, configuration, expected) in [
        (
            "other",
            launch("other", "a"),
            "no debug adapter for the type 'other'",
        ),
        (
            "steps",
            json!({ "type": "steps", "name": "x" }),
            "neither 'launch' nor 'attach'",
        ),
        ("steps", launch("steps", "${file}"), "needs an editor"),
        (
            "steps",
            launch("steps", "${input:none}"),
            "'none' is not defined",
        ),
        (
            "steps",
            launch("steps", "${config:none.such}"),
            "'none.such'",
        ),
    ] {
        let error = begin(&mut host, kind, configuration).unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }

    // An adapter that ends at once: its last words, here or to the client.
    match begin(&mut host, "broken", launch("broken", "a")) {
        Err(error) => assert!(error.to_string().contains("ended at once"), "{error}"),
        Ok(session) => {
            let mut dap = Dap::connect(session.unwrap().port);
            let output = dap.event("output")["output"].clone();
            assert_eq!(output, "no such debugger here\n");
            dap.event("terminated");
            assert!(dap.read().is_none());
        }
    }
}

fn an_empty_configuration_is_the_extensions_to_fill_in(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    let uri = Uri::parse("file:///w/a.txt").unwrap();
    host.open_document(&uri, "plaintext", "one\ntwo\n").unwrap();
    host.set_active_document(Some(&uri)).unwrap();
    let session = begin(&mut host, "steps", json!({})).unwrap().unwrap();
    assert_eq!(session.configuration["program"], "/w/a.txt");
    assert_eq!(session.configuration["type"], "steps");

    let mut proposed = Vec::new();
    for dynamic in [false, true] {
        let found = host
            .call(|host| Box::pin(host.debug_configurations("steps", None, dynamic)))
            .unwrap();
        proposed.extend(found.iter().map(|each| each["name"].clone()));
    }
    assert_eq!(proposed, ["Steps", "Provided", "Found"]);
}

fn an_extension_starts_sessions_through_the_editor(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    // An editor that does not debug.
    let configuration = launch("steps", "a");
    assert_eq!(
        run(&mut host, "start", std::slice::from_ref(&configuration)),
        json!(false)
    );
    host.editor().queue_answer(Answer::Done(true));
    let options = json!({ "noDebug": true });
    assert_eq!(
        run(&mut host, "start", &[configuration.clone(), options]),
        json!(true)
    );
    let folder = Uri::parse("file:///w").unwrap();
    assert_eq!(
        host.editor().asks().last(),
        Some(&Ask::StartDebugging {
            configuration: configuration.clone(),
            folder: Some(folder),
            parent: None,
            no_debug: true,
        })
    );

    // A child of a session.
    let session = begin(&mut host, "steps", configuration.clone())
        .unwrap()
        .unwrap();
    let _parent = Dap::connect(session.port);
    heard_until(&mut host, "active Mine");
    run(&mut host, "startChild", &[launch("steps", "child")]);
    let Some(Ask::StartDebugging { parent, .. }) = host.editor().asks().pop() else {
        panic!("the editor is asked");
    };
    assert_eq!(parent.as_ref(), Some(&session.id));
    let start = DebugStart {
        kind: "steps".into(),
        configuration: launch("steps", "child"),
        folder: None,
        parent,
    };
    let child = host
        .call(|host| Box::pin(host.start_debug_session(&start)))
        .unwrap()
        .unwrap();
    let _child = Dap::connect(child.port);
    heard_until(&mut host, "active Mine");
    let active = run(&mut host, "active", &[]);
    assert_eq!(active["id"], json!(child.id));
    assert_eq!(active["parent"], json!(session.id));
}

const LAUNCH: &str = r#"{
  // what the person wrote
  "version": "0.2.0",
  "configurations": [
    { "type": "steps", "request": "launch", "name": "One", "program": "http://x, }" },
    { "type": "steps", "request": "attach", "name": "Two", "program": "${input:what}", }, /* a comma, */
  ],
  "compounds": [{ "name": "Both", "configurations": ["One", "Two"] }],
  "inputs": [{ "id": "what", "type": "promptString", "description": "What?" }],
}"#;

fn a_configuration_of_launch_json_is_started_by_its_name(runtime: &dyn ExtensionRuntime) {
    let directory = std::env::temp_dir().join(format!(
        "debugging-{:?}-{}",
        runtime.kind(),
        std::process::id()
    ));
    std::fs::create_dir_all(directory.join(".vscode")).unwrap();
    std::fs::write(directory.join(".vscode/launch.json"), LAUNCH).unwrap();
    let mut host = start(runtime);
    let folder = Uri::file(&directory.to_string_lossy(), cfg!(windows));
    host.set_workspace_folders(vec![(folder, "work".into())])
        .unwrap();

    for _ in 0..2 {
        host.editor().queue_answer(Answer::Done(true));
    }
    assert_eq!(run(&mut host, "start", &[json!("Both")]), json!(true));
    let configurations: Vec<Value> = host
        .editor()
        .asks()
        .into_iter()
        .filter_map(|ask| match ask {
            Ask::StartDebugging { configuration, .. } => Some(configuration),
            _ => None,
        })
        .collect();
    assert_eq!(configurations.len(), 2);
    assert_eq!(configurations[0]["program"], "http://x, }");

    host.editor()
        .queue_answer(Answer::Text(Some("typed".into())));
    let session = begin(&mut host, "steps", configurations[1].clone())
        .unwrap()
        .unwrap();
    assert_eq!(session.configuration["program"], "typed");
    assert_eq!(session.configuration.get("__inputs"), None);
    let mut dap = Dap::connect(session.port);
    assert_eq!(dap.launch()["command"], "attach");

    let error = host
        .execute_command_returning("debugging.run", vec![json!("start"), json!("Three")])
        .unwrap_err();
    assert!(error.to_string().contains("'Three' is missing"), "{error}");
    std::fs::remove_dir_all(&directory).ok();
}

fn what_needs_no_session_works(runtime: &dyn ExtensionRuntime) {
    let mut host = start(runtime);
    assert_eq!(
        run(&mut host, "addBreakpoint", &[]),
        json!([1, 0, "string"])
    );
    assert_eq!(
        run(&mut host, "sources", &[]),
        json!(["file:///w/a.txt", "debug:a%20b?ref%3D7"])
    );
    let refused = run(&mut host, "stranger", &[]);
    assert!(refused.as_str().unwrap().contains("'other' debugger"));
}

macro_rules! both_runtimes {
    ($($name:ident),* $(,)?) => {
        mod node {
            use super::*;
            $(#[test] fn $name() { super::$name(&node_runtime()); })*
        }
        mod deno {
            use super::*;
            $(#[test] fn $name() { require!(Deno); super::$name(&deno_runtime()); })*
        }
    };
}

both_runtimes!(
    a_session_goes_through_what_the_extension_says,
    adapters_run_inside_the_extension_or_behind_a_port,
    a_session_that_cannot_start_says_why,
    an_empty_configuration_is_the_extensions_to_fill_in,
    an_extension_starts_sessions_through_the_editor,
    a_configuration_of_launch_json_is_started_by_its_name,
    what_needs_no_session_works,
);
