// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
//! dget — resolve Debian package specs to download URLs.

use std::env;
use std::fs;
use std::process::ExitCode;

use sigmaos_dget::{
    fetch_list, parse_sources_index, parse_spec, read_sources_index, resolve_sources, source_urls,
    SourceEntry, Spec,
};

const USAGE: &str = "usage: dget [options] <spec>...\n\
\x20  spec forms: URL, file.dsc, file.changes, pkg=version, pkg\n\
\x20  For local .dsc/.changes specs, the file itself is read to enumerate\n\
\x20  the Files: download list.\n\
\x20options:\n\
\x20      --base=URL       archive root URL for pool resolution\n\
\x20      --sources=FILE   Debian Sources index (plain or .gz/.xz/.bz2/.lzma)\n\
\x20  -h, --help           this help\n";

fn usage_error(message: &str) -> ExitCode {
    eprintln!("dget: {message}");
    eprintln!("Try 'dget --help' for more information.");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let mut base = String::new();
    let mut sources_file: Option<String> = None;
    let mut specs = Vec::new();
    let argv: Vec<String> = env::args().skip(1).collect();
    let mut i = 0usize;

    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--" {
            specs.extend(argv[i + 1..].iter().cloned());
            break;
        } else if let Some(value) = arg.strip_prefix("--base=") {
            base = value.to_string();
        } else if arg == "--base" {
            i += 1;
            if i >= argv.len() {
                return usage_error("option --base requires an argument");
            }
            base = argv[i].clone();
        } else if let Some(value) = arg.strip_prefix("--sources=") {
            sources_file = Some(value.to_string());
        } else if arg == "--sources" {
            i += 1;
            if i >= argv.len() {
                return usage_error("option --sources requires an argument");
            }
            sources_file = Some(argv[i].clone());
        } else if arg == "-h" || arg == "--help" {
            eprint!("{USAGE}");
            return ExitCode::SUCCESS;
        } else {
            specs.push(arg.clone());
        }
        i += 1;
    }

    if specs.is_empty() {
        eprint!("{USAGE}");
        return ExitCode::from(2);
    }

    let sources_entries: Option<Vec<SourceEntry>> = match &sources_file {
        Some(path) => match read_sources_index(path).and_then(|text| parse_sources_index(&text)) {
            Ok(entries) => Some(entries),
            Err(err) => {
                eprintln!("dget: {err}");
                return ExitCode::from(1);
            }
        },
        None => None,
    };
    let archive_base = if base.is_empty() {
        "https://deb.debian.org/debian".to_string()
    } else {
        base.clone()
    };

    for arg in &specs {
        let spec = match parse_spec(arg) {
            Ok(spec) => spec,
            Err(err) => {
                eprintln!("dget: {err}");
                return ExitCode::from(2);
            }
        };

        if matches!(spec, Spec::Package { .. }) {
            if let Some(entries) = &sources_entries {
                let resolved = match resolve_sources(entries, &spec) {
                    Ok(resolved) => resolved,
                    Err(err) => {
                        eprintln!("dget: {err}");
                        return ExitCode::from(1);
                    }
                };
                if resolved.is_empty() {
                    eprintln!("dget: no matching source entries for {arg}");
                    return ExitCode::from(1);
                }
                for entry in resolved {
                    for url in source_urls(&archive_base, entry) {
                        println!("{url}");
                    }
                }
                continue;
            }
        }

        // For local .dsc/.changes files, read content; URLs pass through
        // fetch_list without content (caller supplies --base + content is
        // unavailable offline → emits the descriptor URL itself).
        let text = match &spec {
            Spec::Dsc(path) | Spec::Changes(path) if !path.contains("://") => {
                match fs::read_to_string(path) {
                    Ok(text) => Some(text),
                    Err(err) => {
                        eprintln!("dget: cannot read {path}: {err}");
                        return ExitCode::from(1);
                    }
                }
            }
            _ => None,
        };
        let effective_base = if base.is_empty() {
            // Derive base from the spec's directory when possible.
            match &spec {
                Spec::Dsc(path) | Spec::Changes(path) => path
                    .rsplit_once('/')
                    .map(|(dir, _)| format!("file://{dir}"))
                    .unwrap_or_default(),
                _ => String::new(),
            }
        } else {
            base.clone()
        };
        match fetch_list(&spec, text.as_deref(), &effective_base) {
            Ok(urls) => {
                for url in urls {
                    println!("{url}");
                }
            }
            Err(err) => {
                eprintln!("dget: {err}");
                return ExitCode::from(1);
            }
        }
    }
    ExitCode::SUCCESS
}
