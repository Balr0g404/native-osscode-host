//! `native-osscode-lsp --runtime <host.js> --extension <folder>...`: serves
//! LSP on stdin and stdout.

use std::io::{self, BufReader};
use std::path::PathBuf;

use native_osscode_lsp::{Server, ServerConfig};

fn usage() -> ! {
    eprintln!("usage: native-osscode-lsp --runtime <runtimes/node/host.js> [--extension <folder>]... [--extensions-dir <folder of extensions>]");
    std::process::exit(2);
}

fn main() {
    let mut runtime = None;
    let mut extensions = Vec::new();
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
    let Some(runtime_script) = runtime else {
        usage()
    };
    let server = Server::launch(
        &ServerConfig {
            runtime_script,
            extensions,
        },
        Box::new(io::stdout()),
    );
    if let Err(error) = server.serve(BufReader::new(io::stdin().lock())) {
        eprintln!("native-osscode-lsp: {error}");
        std::process::exit(1);
    }
}
