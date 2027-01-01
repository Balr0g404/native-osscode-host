//! Debugging. Editors that debug have a client of the Debug Adapter Protocol
//! already: what extensions add is which adapter to run and how. So a session
//! is an address such a client connects to, which the command
//! [`START`] gives; and an extension that starts a session has the client
//! start it (`osscode/startDebugging`).

use std::sync::atomic::Ordering;
use std::time::Duration;

use native_osscode_api::workspace::Uri;
use native_osscode_core::{DebugStart, HostError};
use native_osscode_manifest::{ActivationEvent, Manifest};
use serde_json::{json, Map, Value};

use crate::hub::{lock, Hub, SessionHandle};

/// Prepares a configuration and runs its adapter.
pub(crate) const START: &str = "osscode.debug.start";
/// The configurations extensions propose.
pub(crate) const CONFIGURATIONS: &str = "osscode.debug.configurations";
pub(crate) const COMMANDS: [&str; 2] = [START, CONFIGURATIONS];

/// Where a configuration of an extension says what else there is to know of
/// it: the client gives it back with the rest.
const HIDDEN: &str = "__osscode";

const MAX_DEBUGGERS: usize = 1024;
/// A client starts a session after it asked the person what it needs to.
const START_TIMEOUT: Duration = Duration::from_secs(600);

/// A type of debugger an extension declares.
pub(crate) struct Debugger {
    extension: String,
    kind: String,
    label: String,
    languages: Vec<String>,
}

impl Debugger {
    fn json(&self) -> Value {
        json!({
            "type": self.kind,
            "label": self.label,
            "extension": self.extension,
            "languages": self.languages,
        })
    }
}

/// `contributes.debuggers`. Those without a label only add to the debugger of
/// another extension, as in VS Code.
fn declared(id: &str, manifest: &Manifest) -> Vec<Debugger> {
    let strings = |value: &Value| -> Vec<String> {
        let all = value.as_array().into_iter().flatten();
        all.filter_map(|each| each.as_str().map(str::to_string))
            .collect()
    };
    let debuggers = manifest.contributes.get("debuggers");
    let all = debuggers.and_then(Value::as_array).into_iter().flatten();
    all.filter_map(|each| {
        Some(Debugger {
            extension: id.to_string(),
            kind: each["type"].as_str()?.to_string(),
            label: each["label"].as_str()?.to_string(),
            languages: strings(&each["languages"]),
        })
    })
    .collect()
}

impl Hub {
    pub(crate) fn declare_debuggers(&self, id: &str, manifest: &Manifest) {
        let found = declared(id, manifest);
        if found.is_empty() {
            return;
        }
        let mut debuggers = lock(&self.debuggers);
        debuggers.extend(found);
        debuggers.truncate(MAX_DEBUGGERS);
        drop(debuggers);
        self.tell_debuggers();
    }

    pub(crate) fn forget_debuggers(&self, id: &str) {
        let mut debuggers = lock(&self.debuggers);
        let before = debuggers.len();
        debuggers.retain(|each| each.extension != id);
        let changed = debuggers.len() != before;
        drop(debuggers);
        if changed {
            self.tell_debuggers();
        }
    }

    fn debuggers_json(&self) -> Value {
        let debuggers = lock(&self.debuggers);
        json!({ "debuggers": debuggers.iter().map(Debugger::json).collect::<Vec<_>>() })
    }

    fn tell_debuggers(&self) {
        for session in self.sessions() {
            if session.debugs.load(Ordering::SeqCst) {
                session
                    .output
                    .notify("osscode/debuggers", self.debuggers_json());
            }
        }
    }

    /// `session` debugs: it is told the debuggers there are.
    pub(crate) fn start_debugging_with(&self, session: &SessionHandle) {
        session.debugs.store(true, Ordering::SeqCst);
        session
            .output
            .notify("osscode/debuggers", self.debuggers_json());
    }

    /// The extension of a type of debugger, and the type as it writes it.
    fn debugger_of(&self, kind: &str) -> Option<(String, String)> {
        lock(&self.debuggers)
            .iter()
            .find(|each| each.kind.eq_ignore_ascii_case(kind))
            .map(|each| (each.extension.clone(), each.kind.clone()))
    }

    /// The debugger of the language of the file the person is in.
    fn debugger_of_editor(&self) -> Option<String> {
        let language = self.active_language()?;
        lock(&self.debuggers)
            .iter()
            .find(|each| each.languages.contains(&language))
            .map(|each| each.kind.clone())
    }

    /// Starts the extensions that wait for `event`, this type of debugger or
    /// debugging at all (`AdapterManager.activateDebuggers`).
    async fn activate_debuggers(&self, event: &str, kind: &str) {
        for hosted in self.hosts() {
            for event in ["onDebug", event, &format!("{event}:{kind}")] {
                let event = ActivationEvent::parse(event);
                if hosted.host.would_activate_on(&event) {
                    let _one_at_a_time = hosted.activation.lock().await;
                    if let Err(error) = hosted.host.activate_on(&event).await {
                        self.log(&hosted.id, &format!("did not start: {error}"));
                    }
                }
            }
        }
    }

    /// One of [`COMMANDS`].
    pub(crate) async fn run_debug_command(
        &self,
        command: &str,
        arguments: &[Value],
    ) -> Result<Value, HostError> {
        let first = arguments.first().unwrap_or(&Value::Null);
        let folder = arguments
            .get(1)
            .and_then(|options| options["folder"].as_str())
            .map(str::to_string);
        if command == CONFIGURATIONS {
            return self.debug_configurations(first.as_str(), folder).await;
        }
        self.start_debug_session(first, folder).await
    }

    async fn debug_configurations(
        &self,
        kind: Option<&str>,
        folder: Option<String>,
    ) -> Result<Value, HostError> {
        let wanted: Vec<(String, String)> = lock(&self.debuggers)
            .iter()
            .filter(|each| kind.is_none_or(|kind| each.kind.eq_ignore_ascii_case(kind)))
            .map(|each| (each.extension.clone(), each.kind.clone()))
            .collect();
        let mut all = Vec::new();
        for (extension, kind) in wanted {
            self.activate_debuggers("onDebugInitialConfigurations", &kind)
                .await;
            self.activate_debuggers("onDebugDynamicConfigurations", &kind)
                .await;
            let Some(hosted) = self.host_of(&extension) else {
                continue;
            };
            for dynamic in [false, true] {
                match hosted
                    .host
                    .debug_configurations(&kind, folder.as_deref(), dynamic)
                    .await
                {
                    Ok(found) => all.extend(found),
                    // The others have some to give.
                    Err(error) => self.log(&extension, &format!("no configurations: {error}")),
                }
            }
        }
        Ok(Value::Array(all))
    }

    /// The address of a session, or `null` when the person, or the extension,
    /// gave up.
    async fn start_debug_session(
        &self,
        configuration: &Value,
        folder: Option<String>,
    ) -> Result<Value, HostError> {
        let refused = |message: String| Err(HostError::Runtime(message));
        let mut configuration = match configuration {
            Value::Null => Map::new(),
            Value::Object(map) => map.clone(),
            _ => return refused("a debug configuration is an object".into()),
        };
        let hidden = configuration.remove(HIDDEN).unwrap_or_default();
        let kind = configuration
            .get("type")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| self.debugger_of_editor());
        let Some(kind) = kind else {
            return refused("the configuration has no type, and no debugger is of the language of the active editor".into());
        };
        let Some((extension, kind)) = self.debugger_of(&kind) else {
            return refused(format!("no extension debugs the type {kind}"));
        };
        // As when there is no `launch.json`: the extension fills it in.
        if hidden["empty"].as_bool() == Some(true) {
            configuration.clear();
        }
        if hidden["noDebug"].as_bool() == Some(true) {
            configuration.insert("noDebug".into(), json!(true));
        }
        self.activate_debuggers("onDebugResolve", &kind).await;
        self.activate_debuggers("onDebugAdapterProtocolTracker", &kind)
            .await;
        let Some(hosted) = self.host_of(&extension) else {
            return refused(format!("{extension} is not running"));
        };
        let started = hosted
            .host
            .start_debug_session(&DebugStart {
                kind: kind.clone(),
                configuration: Value::Object(configuration),
                folder: folder.or_else(|| hidden["folder"].as_str().map(str::to_string)),
                parent: hidden["parent"].as_str().map(str::to_string),
            })
            .await?;
        Ok(started.map_or(Value::Null, |session| {
            json!({
                "host": "127.0.0.1",
                "port": session.port,
                "session": session.id,
                "configuration": session.configuration,
            })
        }))
    }

    /// An extension starts a session: the client that debugs does, by
    /// [`START`]. Whether it did.
    pub(crate) fn ask_to_debug(
        &self,
        extension: &str,
        configuration: &Value,
        folder: Option<&Uri>,
        parent: Option<&str>,
        no_debug: bool,
    ) -> bool {
        let session = self
            .sessions()
            .into_iter()
            .rev()
            .find(|session| session.debugs.load(Ordering::SeqCst));
        let Some(session) = session else {
            self.log(
                extension,
                "wants to debug, and this editor does not say that it can",
            );
            return false;
        };
        let mut configuration = configuration.clone();
        if let Some(map) = configuration.as_object_mut() {
            let mut hidden = Map::new();
            hidden.insert("noDebug".into(), json!(no_debug));
            if let Some(folder) = folder {
                hidden.insert("folder".into(), json!(folder.to_string()));
            }
            if let Some(parent) = parent {
                hidden.insert("parent".into(), json!(parent));
            }
            map.insert(HIDDEN.into(), Value::Object(hidden));
        }
        session
            .request(
                "osscode/startDebugging",
                json!({ "extension": extension, "configuration": configuration }),
                START_TIMEOUT,
            )
            .is_some_and(|result| result.as_bool() == Some(true))
    }
}
