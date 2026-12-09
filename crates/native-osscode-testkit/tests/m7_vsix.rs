//! M7 (docs/PLAN.md §29) end to end: a VS Code extension packaged as a VSIX is
//! installed, classified, and — when it has code — run from its install
//! folder by the Node and Deno runtimes.

use native_osscode_api::MessageSeverity;
use native_osscode_core::ExtensionHost;
use native_osscode_platform::NativePlatform;
use native_osscode_runtime::ExtensionRuntime;
use native_osscode_testkit::{deno_runtime, fixture_dir, node_runtime, TestHost};
use native_osscode_vsix::{ExtensionType, IfInstalled, Installer, Vsix};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Temporary directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("native-osscode-m7-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Packages a fixture the way `vsce` lays it out: its files under
/// `extension/`, plus `extension.vsixmanifest` and `[Content_Types].xml`.
fn package(fixture: &str, into: &Path) -> PathBuf {
    let path = into.join(format!("{fixture}.vsix"));
    let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let options = zip::write::SimpleFileOptions::default();
    for (name, content) in [
        ("extension.vsixmanifest", &b"<PackageManifest/>"[..]),
        ("[Content_Types].xml", &b"<Types/>"[..]),
    ] {
        writer.start_file(name, options).unwrap();
        writer.write_all(content).unwrap();
    }
    fn add(writer: &mut zip::ZipWriter<std::fs::File>, root: &Path, dir: &Path) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                add(writer, root, &path);
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            writer
                .start_file(
                    format!("extension/{relative}"),
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
            writer.write_all(&std::fs::read(&path).unwrap()).unwrap();
        }
    }
    let root = fixture_dir(fixture);
    add(&mut writer, &root, &root);
    writer.finish().unwrap();
    path
}

fn installed_hello_world_runs(runtime: &dyn ExtensionRuntime) {
    let work = TempDir::new(&format!("hello-{}", runtime.kind()));
    let vsix = Vsix::open(&package("hello-world", &work.0)).expect("open VSIX");
    let installed = Installer::new(work.0.join("extensions"))
        .install(&vsix, IfInstalled::Replace)
        .expect("install");
    assert_eq!(installed.extension_type(), ExtensionType::Executable);
    assert!(installed
        .location
        .ends_with("native-osscode-host.hello-world-0.0.1"));

    let (host, notifications) =
        ExtensionHost::launch(runtime, &NativePlatform, &installed.location).expect("launch");
    let mut host = TestHost::new(host, notifications);
    host.activate().expect("activate");
    host.execute_command("helloWorld.sayHello")
        .expect("execute");
    assert_eq!(
        host.editor().messages(),
        vec![(MessageSeverity::Information, "Hello World!".to_string())]
    );
    let (status, _editor) = host.shutdown().expect("shutdown");
    assert!(status.expect("exit status").success());
}

#[test]
fn node_runs_a_hello_world_installed_from_a_vsix() {
    installed_hello_world_runs(&node_runtime());
}

#[test]
fn deno_runs_a_hello_world_installed_from_a_vsix() {
    native_osscode_testkit::require!(Deno);
    installed_hello_world_runs(&deno_runtime());
}

#[test]
fn a_theme_installed_from_a_vsix_needs_no_runtime() {
    let work = TempDir::new("theme");
    let vsix = Vsix::open(&package("declarative-theme", &work.0)).expect("open VSIX");
    let installed = Installer::new(work.0.join("extensions"))
        .install(&vsix, IfInstalled::Replace)
        .expect("install");
    assert_eq!(installed.extension_type(), ExtensionType::Declarative);
    assert!(installed.location.join("themes/native-dark.json").is_file());
}
