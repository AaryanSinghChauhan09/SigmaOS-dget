// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
//! dget — resolve Debian package specs to download URLs.

use std::env;
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

use sigmaos_dget::{
    fetch_list, parse_checksum_fields, parse_files, parse_sources_index, parse_spec,
    read_sources_index, resolve_sources, source_urls, verify_download, verify_signature,
    verify_signature_trusted, verify_sumfile, SourceEntry, Spec,
};

const USAGE: &str = "usage: dget [options] <spec>...\n\
\x20  spec forms: URL, file.dsc, file.changes, pkg=version, pkg\n\
\x20  For local .dsc/.changes specs, the file itself is read to enumerate\n\
\x20  the Files: download list.\n\
\x20options:\n\
\x20      --base=URL       archive root URL for pool resolution\n\
\x20      --sources=FILE   Debian Sources index (plain or .gz/.xz/.bz2/.lzma)\n\
\x20      --keyring=FILE   pinned OpenPGP keyring for gpgv signature checks\n\
\x20                       (env: SIGMAOS_GPG_KEYRING)\n\
\x20  -d, --download        download resolved URLs into the current directory\n\
\x20      (uses curl, falls back to wget; verifies Files: checksums\n\
\x20      for local .dsc/.changes specs)\n\
\x20  -h, --help           this help\n";

fn usage_error(message: &str) -> ExitCode {
    eprintln!("dget: {message}");
    eprintln!("Try 'dget --help' for more information.");
    ExitCode::from(2)
}

fn url_filename(url: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit('/').next().unwrap_or("").trim();
    if name.is_empty() {
        "download".to_string()
    } else {
        name.to_string()
    }
}

fn fetch_url(url: &str, dest: &str) -> Result<(), String> {
    match Command::new("curl")
        .args(["-fSL", "--retry", "2", "-o", dest, url])
        .status()
    {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("curl exited with {status}")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            match Command::new("wget").args(["-q", "-O", dest, url]).status() {
                Ok(status) if status.success() => Ok(()),
                Ok(status) => Err(format!("wget exited with {status}")),
                Err(err) => Err(format!("neither curl nor wget available: {err}")),
            }
        }
        Err(err) => Err(format!("cannot run curl: {err}")),
    }
}

fn emit_urls(urls: Vec<String>, base: &str, download: bool) -> Result<(), String> {
    for url in urls {
        if download {
            let target = if url.contains("://") {
                url
            } else {
                format!(
                    "{}/{}",
                    base.trim_end_matches('/'),
                    url.trim_start_matches('/')
                )
            };
            let dest = url_filename(&target);
            fetch_url(&target, &dest).map_err(|err| format!("{target}: {err}"))?;
            println!("{dest}");
        } else {
            println!("{url}");
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut base = String::new();
    let mut sources_file: Option<String> = None;
    let mut keyring = env::var("SIGMAOS_GPG_KEYRING").ok();
    let mut download = false;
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
        } else if let Some(value) = arg.strip_prefix("--keyring=") {
            keyring = Some(value.to_string());
        } else if arg == "--keyring" {
            i += 1;
            if i >= argv.len() {
                return usage_error("option --keyring requires an argument");
            }
            keyring = Some(argv[i].clone());
        } else if arg == "-d" || arg == "--download" {
            download = true;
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
                    if let Err(err) =
                        emit_urls(source_urls(&archive_base, entry), &archive_base, download)
                    {
                        eprintln!("dget: {err}");
                        return ExitCode::from(1);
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
                if let Err(err) = emit_urls(urls, &archive_base, download) {
                    eprintln!("dget: {err}");
                    return ExitCode::from(1);
                }
                // After -d on a local .dsc/.changes, verify every Files:
                // member (size + MD5) like upstream dget does.
                if download {
                    if let (Spec::Dsc(_) | Spec::Changes(_), Some(text)) = (&spec, text.as_deref())
                    {
                        if let Ok(files) = parse_files(text) {
                            // Prefer Checksums-* (SHA-256 etc.) over the
                            // legacy Files: MD5 when both are present.
                            let sums = parse_checksum_fields(text).unwrap_or_default();
                            let members: Vec<&str> = if sums.is_empty() {
                                for file in &files {
                                    if let Err(err) = verify_download(file, Path::new(".")) {
                                        eprintln!("dget: {err}");
                                        return ExitCode::from(1);
                                    }
                                }
                                files.iter().map(|f| f.filename.as_str()).collect()
                            } else {
                                for sf in &sums {
                                    if let Err(err) = verify_sumfile(sf, Path::new(".")) {
                                        eprintln!("dget: {err}");
                                        return ExitCode::from(1);
                                    }
                                }
                                sums.iter().map(|f| f.filename.as_str()).collect()
                            };
                            // Verify detached .asc signatures for downloaded
                            // .dsc/.changes members when present.
                            for name in members {
                                if !(name.ends_with(".dsc") || name.ends_with(".changes")) {
                                    continue;
                                }
                                let asc = Path::new(".").join(format!("{name}.asc"));
                                if !asc.exists() {
                                    continue;
                                }
                                let data = Path::new(".").join(name);
                                let sig_result = match &keyring {
                                    Some(kr) => {
                                        verify_signature_trusted(&asc, &data, Path::new(kr))
                                    }
                                    None => verify_signature(&asc, &data),
                                };
                                if let Err(err) = sig_result {
                                    eprintln!("dget: {err}");
                                    return ExitCode::from(1);
                                }
                            }
                        }
                    }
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
