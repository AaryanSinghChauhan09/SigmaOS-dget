// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
//! dget — resolve Debian package specs to download URLs.

use std::env;
use std::fs;
use std::process::ExitCode;

use sigmaos_dget::{fetch_list, parse_spec, Spec};

const USAGE: &str = "usage: dget [options] <spec>...\n\
\x20  spec forms: URL, file.dsc, file.changes, pkg=version, pkg\n\
\x20  For .dsc/.changes specs, --dsc-content or a readable local file is\n\
\x20  used to enumerate the Files: download list.\n\
\x20options:\n\
\x20      --base=URL       base directory URL for file resolution\n\
\x20  -h, --help           this help\n";

fn main() -> ExitCode {
    let mut base = String::new();
    let mut specs = Vec::new();
    for a in env::args().skip(1) {
        if let Some(v) = a.strip_prefix("--base=") {
            base = v.to_string();
        } else {
            specs.push(a);
        }
    }
    if specs.iter().any(|a| a == "-h" || a == "--help") || specs.is_empty() {
        eprint!("{USAGE}");
        return ExitCode::from(if specs.is_empty() { 2 } else { 0 });
    }

    for arg in &specs {
        let spec = match parse_spec(arg) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("dget: {e}");
                return ExitCode::from(2);
            }
        };
        // For local .dsc/.changes files, read content; URLs pass through
        // fetch_list without content (caller supplies --base + content is
        // unavailable offline → emits the descriptor URL itself).
        let text = match &spec {
            Spec::Dsc(p) | Spec::Changes(p) if !p.contains("://") => match fs::read_to_string(p) {
                Ok(t) => Some(t),
                Err(e) => {
                    eprintln!("dget: cannot read {p}: {e}");
                    return ExitCode::from(1);
                }
            },
            _ => None,
        };
        let effective_base = if base.is_empty() {
            // Derive base from the spec's directory when possible.
            match &spec {
                Spec::Dsc(p) | Spec::Changes(p) => p
                    .rsplit_once('/')
                    .map(|(d, _)| format!("file://{d}"))
                    .unwrap_or_default(),
                _ => String::new(),
            }
        } else {
            base.clone()
        };
        match fetch_list(&spec, text.as_deref(), &effective_base) {
            Ok(urls) => {
                for u in urls {
                    println!("{u}");
                }
            }
            Err(e) => {
                eprintln!("dget: {e}");
                return ExitCode::from(1);
            }
        }
    }
    ExitCode::SUCCESS
}
