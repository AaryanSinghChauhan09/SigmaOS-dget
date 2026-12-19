// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::process::Command;

const SOURCES: &str = "\
Package: foo
Version: 1.0-1
Directory: pool/main/f/foo
Files:
 d41d8cd98f00b204e9800998ecf8427e 102400 foo_1.0.orig.tar.gz
 098f6bcd4621d373cade4e832627b4f6 1024 foo_1.0-1.dsc

Package: foo
Version: 1.2-1
Directory: pool/main/f/foo
Files:
 d41d8cd98f00b204e9800998ecf8427e 102400 foo_1.2.orig.tar.gz
 098f6bcd4621d373cade4e832627b4f6 1024 foo_1.2-1.dsc
";

fn sources_file(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "sigmaos-dget-{name}-{}.Sources",
        std::process::id()
    ))
}

fn write_sources(name: &str) -> PathBuf {
    let path = sources_file(name);
    fs::write(&path, SOURCES).unwrap();
    path
}

#[test]
fn cli_sources_resolves_package_and_version() {
    let path = write_sources("resolve");

    let newest = Command::new(env!("CARGO_BIN_EXE_dget"))
        .args(["--sources", path.to_str().unwrap(), "foo"])
        .output()
        .unwrap();
    assert!(newest.status.success());
    let stdout = String::from_utf8(newest.stdout).unwrap();
    assert!(stdout.contains("/pool/main/f/foo/foo_1.2.orig.tar.gz"));
    assert!(stdout.contains("/pool/main/f/foo/foo_1.2-1.dsc"));
    assert!(!stdout.contains("foo_1.0.orig.tar.gz"));

    let exact = Command::new(env!("CARGO_BIN_EXE_dget"))
        .args(["--sources", path.to_str().unwrap(), "foo=1.0-1"])
        .output()
        .unwrap();
    assert!(exact.status.success());
    let stdout = String::from_utf8(exact.stdout).unwrap();
    assert!(stdout.contains("/pool/main/f/foo/foo_1.0.orig.tar.gz"));
    assert!(stdout.contains("/pool/main/f/foo/foo_1.0-1.dsc"));
    assert!(!stdout.contains("foo_1.2.orig.tar.gz"));

    fs::remove_file(path).ok();
}

#[test]
fn cli_download_file_url() {
    let has_downloader = Command::new("curl").arg("--version").output().is_ok()
        || Command::new("wget").arg("--version").output().is_ok();
    if !has_downloader {
        return;
    }

    let tag = format!("sigmaos-dget-dl-{}", std::process::id());
    let src_dir = std::env::temp_dir().join(&tag).join("src");
    let dst_dir = std::env::temp_dir().join(&tag).join("dst");
    fs::create_dir_all(&src_dir).unwrap();
    fs::create_dir_all(&dst_dir).unwrap();
    let source = src_dir.join("payload.tar.gz");
    fs::write(&source, b"dget-download-ok\n").unwrap();
    let url = format!("file://{}", source.display());

    let output = Command::new(env!("CARGO_BIN_EXE_dget"))
        .args(["--download", &url])
        .current_dir(&dst_dir)
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let saved = dst_dir.join("payload.tar.gz");
    assert_eq!(fs::read(&saved).unwrap(), b"dget-download-ok\n");
    assert!(String::from_utf8_lossy(&output.stdout).contains("payload.tar.gz"));

    fs::remove_dir_all(std::env::temp_dir().join(&tag)).ok();
}

#[test]
fn cli_sources_missing_package_fails() {
    let path = write_sources("missing");

    let output = Command::new(env!("CARGO_BIN_EXE_dget"))
        .args(["--sources", path.to_str().unwrap(), "baz"])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("no matching source entries"));

    fs::remove_file(path).ok();
}
