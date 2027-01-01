//! `native-osscode-lsp --runtime <host.js> --extension <folder>...`: serves
//! LSP on stdin and stdout.

use std::io::{self, BufReader};
use std::path::PathBuf;

use native_osscode_lsp::{PermissionRules, RuntimeKind, Server, ServerConfig, Storage};

fn usage() -> ! {
    eprintln!("usage: native-osscode-lsp --runtime <runtimes/node/host.js> [--deno] [--extension <folder>]... [--extensions-dir <folder of extensions>] [--untrusted] [--storage-dir <folder>] [--permissions <file>]\n       native-osscode-lsp --connect <socket of a program that runs the extensions>");
    std::process::exit(2);
}

fn main() {
    let mut runtime = None;
    let mut connect: Option<PathBuf> = None;
    let mut extensions = Vec::new();
    let mut workspace_trusted = true;
    let mut storage = Storage::default();
    let mut kind = RuntimeKind::Node;
    let mut permissions = PermissionRules::default();
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let mut value = || {
            arguments
                .next()
                .map(PathBuf::from)
                .unwrap_or_else(|| usage())
        };
        match argument.as_str() {
            "--runtime" => runtime = Some(value()),
            "--extension" => extensions.push(value()),
            "--connect" => connect = Some(value()),
            // The workspace is not trusted (VS Code's Restricted Mode).
            "--untrusted" => workspace_trusted = false,
            // Where extensions keep their state, instead of the person's
            // data directory.
            "--storage-dir" => storage = Storage::Directory(value()),
            // The script of `--runtime` is for Deno.
            "--deno" => kind = RuntimeKind::Deno,
            // What each extension may do.
            "--permissions" => {
                let file = value();
                permissions = PermissionRules::load(&file).unwrap_or_else(|error| {
                    eprintln!("native-osscode-lsp: {}: {error}", file.display());
                    std::process::exit(1);
                });
            }
            "--extensions-dir" => {
                let directory = value();
                let Ok(entries) = std::fs::read_dir(&directory) else {
                    eprintln!("native-osscode-lsp: cannot read {}", directory.display());
                    std::process::exit(1);
                };
                let mut found: Vec<PathBuf> = entries
                    .flatten()
                    // Real folders only: a link could point anywhere, and the
                    // hidden ones are an installer's temporaries.
                    .filter(|entry| {
                        !entry.file_name().to_string_lossy().starts_with('.')
                            && entry
                                .file_type()
                                .is_ok_and(|kind| kind.is_dir() && !kind.is_symlink())
                    })
                    .map(|entry| entry.path())
                    .collect();
                found.sort();
                extensions.extend(found);
            }
            _ => usage(),
        }
    }
    if let Some(socket) = connect {
        // A relay to a program that already runs the extensions.
        if let Err(error) = native_osscode_lsp::relay_to_socket(&socket) {
            eprintln!("native-osscode-lsp: {}: {error}", socket.display());
            std::process::exit(1);
        }
        return;
    }
    let Some(runtime_script) = runtime else {
        usage()
    };
    let server = Server::launch(&ServerConfig {
        runtime: kind,
        runtime_script,
        extensions,
        workspace_trusted,
        storage,
        permissions,
    });
    if let Err(error) = server.serve(BufReader::new(io::stdin().lock()), Box::new(io::stdout())) {
        eprintln!("native-osscode-lsp: {error}");
        std::process::exit(1);
    }
}
