// SPDX-License-Identifier: GPL-3.0-or-later
#![forbid(unsafe_code)]
//! dget-compatible Debian source package fetcher model.
//!
//! devscripts' `dget` takes package specs — `.dsc`/`.changes` files or
//! URLs, `pkg=version`, or bare package names — resolves them against the
//! archive, downloads the `.dsc`, reads its `Files:` field, then fetches
//! every listed tarball/diff. This module implements the offline parts:
//! spec parsing, `.dsc`/`.changes` deb822 parsing, `Files:` extraction,
//! and download-list construction.

use std::cmp::Ordering;
use std::fs;
use std::path::Path;
use std::process::Command;

/// Errors parsing dget arguments or control files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DgetError {
    /// Argument wasn't a recognized spec.
    BadSpec(String),
    /// Control file missing `Files:` field.
    NoFilesField,
    /// Malformed `Files:` row.
    BadFilesRow(String),
    /// Filesystem/process failure while reading an index.
    Io(String),
    /// Downloaded file failed size or checksum verification.
    VerifyFailed(String),
}

impl std::fmt::Display for DgetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadSpec(s) => write!(f, "cannot parse package spec {s:?}"),
            Self::NoFilesField => write!(f, "control file has no Files: field"),
            Self::BadFilesRow(s) => write!(f, "malformed Files row: {s:?}"),
            Self::Io(s) => write!(f, "{s}"),
            Self::VerifyFailed(s) => write!(f, "{s}"),
        }
    }
}

impl std::error::Error for DgetError {}

/// What a dget argument refers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spec {
    /// A `.dsc` source descriptor file (path or URL).
    Dsc(String),
    /// A `.changes` file.
    Changes(String),
    /// A direct file URL (`.deb`, tarball, etc.).
    Url(String),
    /// `pkg=version` or `pkg` — resolved via the archive index.
    Package {
        name: String,
        version: Option<String>,
    },
}

/// Classify a dget command-line argument.
pub fn parse_spec(arg: &str) -> Result<Spec, DgetError> {
    if arg.contains("://") || arg.starts_with("www.") {
        // URL-ish: classify by suffix.
        let lower = arg.to_lowercase();
        if lower.ends_with(".dsc") {
            return Ok(Spec::Dsc(arg.to_string()));
        }
        if lower.ends_with(".changes") {
            return Ok(Spec::Changes(arg.to_string()));
        }
        if lower.ends_with(".deb")
            || lower.ends_with(".tar.gz")
            || lower.ends_with(".tar.xz")
            || lower.ends_with(".tar.bz2")
            || lower.ends_with(".diff.gz")
            || lower.ends_with(".buildinfo")
        {
            return Ok(Spec::Url(arg.to_string()));
        }
        return Ok(Spec::Dsc(arg.to_string())); // directory index → find .dsc
    }
    if arg.ends_with(".dsc") || arg.ends_with(".changes") {
        return Ok(if arg.ends_with(".dsc") {
            Spec::Dsc(arg.to_string())
        } else {
            Spec::Changes(arg.to_string())
        });
    }
    // `pkg=version` or `pkg`
    if let Some((name, ver)) = arg.split_once('=') {
        if !name.is_empty() {
            return Ok(Spec::Package {
                name: name.to_string(),
                version: Some(ver.to_string()),
            });
        }
    }
    if !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.' | '_'))
    {
        return Ok(Spec::Package {
            name: arg.to_string(),
            version: None,
        });
    }
    Err(DgetError::BadSpec(arg.to_string()))
}

/// A file entry from a `.dsc`/`.changes` `Files:` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DscFile {
    /// Section the file belongs to (`Files` for .dsc; the stanza name for
    /// .changes, e.g. the binary package name).
    pub section: String,
    /// Algorithm/checksum value.
    pub checksum: String,
    /// Size in bytes.
    pub size: u64,
    /// Filename.
    pub filename: String,
}

/// Parse one `Files:`-style field body into file entries.
fn parse_files_value(section: &str, value: &str) -> Result<Vec<DscFile>, DgetError> {
    let mut out = Vec::new();
    for row in value.lines() {
        let mut it = row.split_whitespace();
        let (Some(sum), Some(sz), Some(name)) = (it.next(), it.next(), it.next()) else {
            return Err(DgetError::BadFilesRow(row.to_string()));
        };
        if sum.len() < 32 || !sz.chars().all(|c| c.is_ascii_digit()) {
            return Err(DgetError::BadFilesRow(row.to_string()));
        }
        let size = sz
            .parse::<u64>()
            .map_err(|_| DgetError::BadFilesRow(row.to_string()))?;
        out.push(DscFile {
            section: section.to_string(),
            checksum: sum.to_string(),
            size,
            filename: name.to_string(),
        });
    }
    Ok(out)
}

/// Split deb822-ish content into `(key, value)` fields with indented
/// continuation lines folded into the value.
fn deb822_fields(text: &str) -> Vec<(String, String)> {
    let mut fields: Vec<(String, String)> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim_end();
        if line.trim().is_empty() {
            continue;
        }
        if raw.starts_with(' ') || raw.starts_with('\t') {
            if let Some((_, v)) = fields.last_mut() {
                let cont = raw
                    .strip_prefix(|ch| ch == ' ' || ch == '\t')
                    .unwrap_or(raw);
                if !v.is_empty() {
                    v.push('\n');
                }
                v.push_str(cont);
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            fields.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    fields
}

/// Parse `.dsc` or `.changes` content into file entries.
///
/// `.dsc`: single `Files:` field, rows `<md5> <size> <name>`.
/// `.changes`: multiple `<pkg>_*.changes`-style fields — each stanza field
/// named after a binary package contains the same row format. We treat
/// every multiline `checksum size name` block as a file list.
pub fn parse_files(text: &str) -> Result<Vec<DscFile>, DgetError> {
    let mut out = Vec::new();
    for (key, value) in deb822_fields(text) {
        // Only the `Files:` field lists archive members in both .dsc and
        // .changes (Checksums-* fields would double-count).
        if !key.eq_ignore_ascii_case("files") {
            continue;
        }
        out.extend(parse_files_value(&key, &value)?);
    }
    if out.is_empty() {
        return Err(DgetError::NoFilesField);
    }
    Ok(out)
}

/// Checksum algorithm named by a `Checksums-*` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SumAlgo {
    /// MD5 (legacy `Files:` checksum).
    Md5,
    /// SHA-1.
    Sha1,
    /// SHA-256.
    Sha256,
    /// SHA-512.
    Sha512,
}

impl SumAlgo {
    fn tool(self) -> &'static str {
        match self {
            Self::Md5 => "md5sum",
            Self::Sha1 => "sha1sum",
            Self::Sha256 => "sha256sum",
            Self::Sha512 => "sha512sum",
        }
    }

    fn parse(suffix: &str) -> Option<Self> {
        match suffix.to_ascii_lowercase().as_str() {
            "md5" => Some(Self::Md5),
            "sha1" => Some(Self::Sha1),
            "sha256" => Some(Self::Sha256),
            "sha512" => Some(Self::Sha512),
            _ => None,
        }
    }
}

/// A file entry from a `Checksums-*` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SumFile {
    /// Checksum algorithm for this row.
    pub algo: SumAlgo,
    /// Hex digest.
    pub checksum: String,
    /// Size in bytes.
    pub size: u64,
    /// Filename.
    pub filename: String,
}

/// Parse `Checksums-MD5:`/`Checksums-SHA1:`/`Checksums-SHA256:`/
/// `Checksums-SHA512:` fields into per-file entries.
///
/// When several algorithms cover the same file, only the strongest
/// (SHA-512 > SHA-256 > SHA-1 > MD5) is kept. Unknown `Checksums-*`
/// algorithms are ignored so newer fields don't break parsing.
pub fn parse_checksum_fields(text: &str) -> Result<Vec<SumFile>, DgetError> {
    let mut best: std::collections::BTreeMap<String, (u8, SumFile)> =
        std::collections::BTreeMap::new();
    for (key, value) in deb822_fields(text) {
        let lower = key.to_ascii_lowercase();
        let Some(suffix) = lower.strip_prefix("checksums-") else {
            continue;
        };
        let Some(algo) = SumAlgo::parse(suffix) else {
            continue;
        };
        for row in value.lines() {
            let mut it = row.split_whitespace();
            let (Some(sum), Some(sz), Some(name)) = (it.next(), it.next(), it.next()) else {
                return Err(DgetError::BadFilesRow(row.to_string()));
            };
            if sum.len() < 32 || !sz.chars().all(|c| c.is_ascii_digit()) {
                return Err(DgetError::BadFilesRow(row.to_string()));
            }
            let size = sz
                .parse::<u64>()
                .map_err(|_| DgetError::BadFilesRow(row.to_string()))?;
            let rank = match algo {
                SumAlgo::Md5 => 0,
                SumAlgo::Sha1 => 1,
                SumAlgo::Sha256 => 2,
                SumAlgo::Sha512 => 3,
            };
            let entry = SumFile {
                algo,
                checksum: sum.to_string(),
                size,
                filename: name.to_string(),
            };
            match best.get(&entry.filename) {
                Some((r, _)) if *r >= rank => {}
                _ => {
                    best.insert(entry.filename.clone(), (rank, entry));
                }
            }
        }
    }
    Ok(best.into_values().map(|(_, f)| f).collect())
}

/// Build the download URL list for a `.dsc`'s file entries.
///
/// `base` is the directory URL the `.dsc` itself came from (e.g.
/// `http://deb.debian.org/debian/pool/main/f/foo/`). The `.dsc` is fetched
/// last so partial downloads don't look complete — matching dget, which
/// downloads source files before the descriptor.
pub fn download_urls(base: &str, files: &[DscFile]) -> Vec<String> {
    let base = base.trim_end_matches('/');
    let mut names: Vec<&str> = files.iter().map(|f| f.filename.as_str()).collect();
    // .dsc/.changes last, followed by their detached signatures.
    names.sort_by_key(|n| n.ends_with(".dsc") || n.ends_with(".changes"));
    let mut urls: Vec<String> = names.iter().map(|n| format!("{base}/{n}")).collect();
    for name in &names {
        if name.ends_with(".dsc") || name.ends_with(".changes") {
            urls.push(format!("{base}/{name}.asc"));
        }
    }
    urls
}

fn verify_member(
    filename: &str,
    size: u64,
    algo: SumAlgo,
    checksum: &str,
    dir: &Path,
) -> Result<(), DgetError> {
    let path = dir.join(filename);
    let meta = fs::metadata(&path)
        .map_err(|e| DgetError::Io(format!("cannot stat {}: {e}", path.display())))?;
    if meta.len() != size {
        return Err(DgetError::VerifyFailed(format!(
            "{filename}: size mismatch: expected {size}, got {}",
            meta.len()
        )));
    }
    let output = Command::new(algo.tool())
        .arg("--")
        .arg(&path)
        .output()
        .map_err(|e| DgetError::Io(format!("cannot run {}: {e}", algo.tool())))?;
    if !output.status.success() {
        return Err(DgetError::Io(format!(
            "{} failed for {}: {}",
            algo.tool(),
            path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let actual = String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if actual != checksum.to_ascii_lowercase() {
        return Err(DgetError::VerifyFailed(format!(
            "{filename}: {} mismatch: expected {checksum}, got {actual}",
            algo.tool()
        )));
    }
    Ok(())
}

/// Verify a downloaded file against its `Files:` row (size + MD5).
///
/// Debian `Files:` checksums are MD5; stronger `Checksums-*` fields are
/// handled by [`verify_sumfile`]. Uses the system `md5sum` so no crypto
/// dependency is required.
pub fn verify_download(file: &DscFile, dir: &Path) -> Result<(), DgetError> {
    verify_member(&file.filename, file.size, SumAlgo::Md5, &file.checksum, dir)
}

/// Verify a downloaded file against a `Checksums-*` row (size + digest).
pub fn verify_sumfile(file: &SumFile, dir: &Path) -> Result<(), DgetError> {
    verify_member(&file.filename, file.size, file.algo, &file.checksum, dir)
}

/// Verify a detached ASCII-armored signature (`.asc`) over `data`.
///
/// Uses `gpg --verify`; exit status 0 means the signature is cryptographically
/// good. Key trust is not enforced — callers needing strong trust should pin
/// keys via a dedicated keyring or `gpgv`.
pub fn verify_signature(asc_path: &Path, data_path: &Path) -> Result<(), DgetError> {
    let output = Command::new("gpg")
        .args(["--batch", "--verify"])
        .arg(asc_path)
        .arg(data_path)
        .output()
        .map_err(|e| DgetError::Io(format!("cannot run gpg: {e}")))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(DgetError::VerifyFailed(format!(
            "bad signature for {}: {}",
            data_path.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )))
    }
}

/// Verify a detached `.asc` signature against a pinned keyring using
/// `gpgv` — strong trust: the signing key must be present in `keyring`.
///
/// `keyring` is a binary or ASCII-armored OpenPGP keyring (e.g. produced
/// by `gpg --export`). Signature file must be passed before the data.
pub fn verify_signature_trusted(
    asc_path: &Path,
    data_path: &Path,
    keyring: &Path,
) -> Result<(), DgetError> {
    let output = Command::new("gpgv")
        .arg("--keyring")
        .arg(keyring)
        .arg(asc_path)
        .arg(data_path)
        .output()
        .map_err(|e| DgetError::Io(format!("cannot run gpgv: {e}")))?;
    if output.status.success() {
        Ok(())
    } else {
        let detail = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stderr),
            String::from_utf8_lossy(&output.stdout)
        );
        Err(DgetError::VerifyFailed(format!(
            "untrusted/bad signature for {}: {}",
            data_path.display(),
            detail.trim()
        )))
    }
}

/// Derive candidate `.dsc` URLs for `pkg=version` or `pkg` specs.
///
/// Debian pool layout: `pool/<component>/<prefix>/<source>/<file>` where
/// the `.dsc` filename is `<name>_<version>.dsc`. We can't know the
/// component without an index, so we emit the lookup pattern for each
/// component — callers with an index should filter. For `pkg` without a
/// version, version is `*`-style: caller substitutes after index lookup.
pub fn package_dsc_candidates(spec: &Spec) -> Vec<String> {
    let Spec::Package { name, version } = spec else {
        return Vec::new();
    };
    let name = name.to_ascii_lowercase();
    let ver = version.clone().unwrap_or_else(|| "VERSION".to_string());
    let file = format!("{name}_{ver}.dsc");
    // Prefix rule: len 1→"1", 2→"2", 3→"3/<c>", else "<c>".
    let prefix = match name.len() {
        0 => String::new(),
        1 => "1".to_string(),
        2 => "2".to_string(),
        3 => format!("3/{}", &name[..1]),
        _ => name[..1].to_string(),
    };
    ["main", "contrib", "non-free", "non-free-firmware"]
        .iter()
        .map(|c| format!("pool/{c}/{prefix}/{name}/{file}"))
        .collect()
}

/// One stanza of a Debian `Sources` index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceEntry {
    /// Source package name (`Package` field).
    pub package: String,
    /// Source version (`Version` field).
    pub version: String,
    /// Pool directory holding the files (`Directory` field).
    pub directory: String,
    /// Files listed by the stanza's `Files:` field.
    pub files: Vec<DscFile>,
}

/// Split deb822 text into stanzas of `Key: value` fields.
fn deb822_stanzas(text: &str) -> Vec<Vec<(String, String)>> {
    let mut stanzas = Vec::new();
    let mut fields: Vec<(String, String)> = Vec::new();
    for raw in text.lines() {
        if raw.trim().is_empty() {
            if !fields.is_empty() {
                stanzas.push(std::mem::take(&mut fields));
            }
            continue;
        }
        if raw.starts_with(' ') || raw.starts_with('\t') {
            if let Some((_, v)) = fields.last_mut() {
                let cont = raw
                    .strip_prefix(|ch| ch == ' ' || ch == '\t')
                    .unwrap_or(raw);
                if !v.is_empty() {
                    v.push('\n');
                }
                v.push_str(cont);
            }
            continue;
        }
        if let Some((k, v)) = raw.split_once(':') {
            fields.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    if !fields.is_empty() {
        stanzas.push(fields);
    }
    stanzas
}

/// Parse a Debian `Sources` index into source entries.
pub fn parse_sources_index(text: &str) -> Result<Vec<SourceEntry>, DgetError> {
    let mut entries = Vec::new();
    for stanza in deb822_stanzas(text) {
        let mut package = None;
        let mut version = None;
        let mut directory = None;
        let mut files = None;
        for (key, value) in stanza {
            match key.to_ascii_lowercase().as_str() {
                "package" => package = Some(value),
                "version" => version = Some(value),
                "directory" => directory = Some(value),
                "files" => files = Some(value),
                _ => {}
            }
        }
        let (Some(package), Some(version), Some(directory)) = (package, version, directory) else {
            continue;
        };
        let files = match files {
            Some(value) => parse_files_value("Files", &value)?,
            None => Vec::new(),
        };
        entries.push(SourceEntry {
            package,
            version,
            directory,
            files,
        });
    }
    Ok(entries)
}

fn cmp_numstr(a: &str, b: &str) -> Ordering {
    let a = a.trim_start_matches('0');
    let b = b.trim_start_matches('0');
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn order_byte(c: u8) -> i32 {
    if c == b'~' {
        -1
    } else if c == 0 {
        0
    } else {
        i32::from(c)
    }
}

/// Debian version string comparison for upstream/revision parts.
fn ver_strcmp(a: &str, b: &str) -> Ordering {
    let a = a.as_bytes();
    let b = b.as_bytes();
    let (mut i, mut j) = (0usize, 0usize);
    loop {
        if i >= a.len() && j >= b.len() {
            return Ordering::Equal;
        }
        let da = i < a.len() && a[i].is_ascii_digit();
        let db = j < b.len() && b[j].is_ascii_digit();
        if da && db {
            let si = i;
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let na = std::str::from_utf8(&a[si..i]).unwrap_or("");
            let nb = std::str::from_utf8(&b[sj..j]).unwrap_or("");
            let ord = cmp_numstr(na, nb);
            if ord != Ordering::Equal {
                return ord;
            }
            continue;
        }
        let ca = if i < a.len() { a[i] } else { 0 };
        let cb = if j < b.len() { b[j] } else { 0 };
        let (oa, ob) = (order_byte(ca), order_byte(cb));
        if oa != ob {
            return oa.cmp(&ob);
        }
        i += 1;
        j += 1;
    }
}

fn split_epoch(version: &str) -> (&str, &str) {
    match version.split_once(':') {
        Some((epoch, rest)) => (epoch, rest),
        None => ("0", version),
    }
}

fn split_revision(version: &str) -> (&str, &str) {
    match version.rsplit_once('-') {
        Some((upstream, revision)) => (upstream, revision),
        None => (version, ""),
    }
}

/// Debian policy version ordering: epoch, upstream, then revision.
pub fn compare_debian_versions(a: &str, b: &str) -> Ordering {
    let (ea, ra) = split_epoch(a);
    let (eb, rb) = split_epoch(b);
    let ord = cmp_numstr(ea, eb);
    if ord != Ordering::Equal {
        return ord;
    }
    let (ua, da) = split_revision(ra);
    let (ub, db) = split_revision(rb);
    let ord = ver_strcmp(ua, ub);
    if ord != Ordering::Equal {
        return ord;
    }
    ver_strcmp(da, db)
}

/// Resolve a `Spec::Package` against parsed `Sources` index entries.
///
/// `pkg=version` keeps exact matches; bare `pkg` keeps the newest version
/// (all entries tied at that version are returned).
pub fn resolve_sources<'a>(
    entries: &'a [SourceEntry],
    spec: &Spec,
) -> Result<Vec<&'a SourceEntry>, DgetError> {
    let Spec::Package { name, version } = spec else {
        return Err(DgetError::BadSpec(format!("{spec:?}")));
    };
    let mut matches: Vec<&SourceEntry> = entries
        .iter()
        .filter(|entry| entry.package == *name)
        .collect();
    if matches.is_empty() {
        return Ok(matches);
    }
    if let Some(version) = version {
        matches.retain(|entry| entry.version == *version);
        return Ok(matches);
    }
    let mut best: Option<&str> = None;
    for entry in &matches {
        let version = entry.version.as_str();
        best = Some(match best {
            None => version,
            Some(current) if compare_debian_versions(version, current) == Ordering::Greater => {
                version
            }
            Some(current) => current,
        });
    }
    if let Some(best_version) = best {
        matches.retain(|entry| entry.version == best_version);
    }
    Ok(matches)
}

/// `.dsc` filename for a source entry; epoch `:` is percent-encoded.
fn dsc_filename(package: &str, version: &str) -> String {
    format!("{}_{}.dsc", package, version.replace(':', "%3a"))
}

/// Ordered download URLs for one resolved `Sources` entry.
///
/// `base` is the archive root (for example `https://deb.debian.org/debian`);
/// `entry.directory` is appended to reach the pool directory. The `.dsc` is
/// emitted last, matching `download_urls`.
pub fn source_urls(base: &str, entry: &SourceEntry) -> Vec<String> {
    let base = base.trim_end_matches('/');
    let directory = entry.directory.trim_matches('/');
    let mut names: Vec<String> = entry
        .files
        .iter()
        .map(|file| file.filename.clone())
        .collect();
    let dsc = dsc_filename(&entry.package, &entry.version);
    if !names.iter().any(|name| name == &dsc) {
        names.push(dsc);
    }
    names.sort_by_key(|name| name.ends_with(".dsc") || name.ends_with(".changes"));
    let mut urls: Vec<String> = names
        .iter()
        .map(|name| format!("{base}/{directory}/{name}"))
        .collect();
    for name in &names {
        if name.ends_with(".dsc") || name.ends_with(".changes") {
            urls.push(format!("{base}/{directory}/{name}.asc"));
        }
    }
    urls
}

/// Read a `Sources` index, decompressing common archive extensions.
pub fn read_sources_index(path: &str) -> Result<String, DgetError> {
    let decompressor: &[&str] = if path.ends_with(".gz") {
        &["gzip", "-dc"]
    } else if path.ends_with(".xz") {
        &["xz", "-dc"]
    } else if path.ends_with(".bz2") {
        &["bzip2", "-dc"]
    } else if path.ends_with(".lzma") {
        &["lzma", "-dc"]
    } else {
        &[]
    };
    if decompressor.is_empty() {
        return fs::read_to_string(path)
            .map_err(|err| DgetError::Io(format!("cannot read {path}: {err}")));
    }
    let output = Command::new(decompressor[0])
        .args(&decompressor[1..])
        .arg(path)
        .output()
        .map_err(|err| DgetError::Io(format!("cannot run {}: {err}", decompressor[0])))?;
    if !output.status.success() {
        return Err(DgetError::Io(format!(
            "{} failed for {path}",
            decompressor[0]
        )));
    }
    String::from_utf8(output.stdout).map_err(|err| DgetError::Io(err.to_string()))
}

/// Everything dget would fetch for one spec, given the `.dsc` content
/// (when the spec is a .dsc/.changes). For `Spec::Url` the URL itself.
pub fn fetch_list(
    spec: &Spec,
    dsc_text: Option<&str>,
    base: &str,
) -> Result<Vec<String>, DgetError> {
    match spec {
        Spec::Url(u) => Ok(vec![u.clone()]),
        Spec::Dsc(_) | Spec::Changes(_) => {
            let text = dsc_text.ok_or(DgetError::NoFilesField)?;
            let files = parse_files(text)?;
            Ok(download_urls(base, &files))
        }
        Spec::Package { .. } => Ok(package_dsc_candidates(spec)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DSC: &str = "\
Format: 3.0 (quilt)
Source: foo
Binary: foo
Version: 1.2-1
Files:
 d41d8cd98f00b204e9800998ecf8427e 102400 foo_1.2.orig.tar.gz
 5d41402abc4b2a76b9719d911017c592 51200 foo_1.2-1.debian.tar.xz
 098f6bcd4621d373cade4e832627b4f6 1024 foo_1.2-1.dsc
";

    #[test]
    fn parse_dsc_files() {
        let files = parse_files(DSC).unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(files[0].filename, "foo_1.2.orig.tar.gz");
        assert_eq!(files[0].size, 102400);
        assert_eq!(files[0].section, "Files");
    }

    #[test]
    fn parse_changes_files_field() {
        let ch = "\
Format: 1.8
Source: foo
Binary: foo
Version: 1.2-1
Files:
 d41d8cd98f00b204e9800998ecf8427e 102400 foo_1.2.orig.tar.gz
 5d41402abc4b2a76b9719d911017c592 51200 foo_1.2-1.debian.tar.xz
 11111111111111111111111111111111 500 foo_1.2-1_amd64.deb
Checksums-Sha256:
 aaaa 100 foo_1.2.orig.tar.gz
";
        let files = parse_files(ch).unwrap();
        // Only Files: rows — Checksums-Sha256 must not double-count.
        assert_eq!(files.len(), 3);
        assert!(files.iter().any(|f| f.filename.ends_with("_amd64.deb")));
    }

    #[test]
    fn no_files_field_errors() {
        assert_eq!(parse_files("Version: 1\n"), Err(DgetError::NoFilesField));
    }

    #[test]
    fn download_urls_dsc_last() {
        let files = parse_files(DSC).unwrap();
        let urls = download_urls("http://x/pool/main/f/foo", &files);
        assert_eq!(urls.len(), 4);
        assert!(urls[0].ends_with("foo_1.2.orig.tar.gz"));
        assert!(urls[1].ends_with("foo_1.2-1.debian.tar.xz"));
        assert!(urls[2].ends_with("foo_1.2-1.dsc"));
        assert!(urls[3].ends_with("foo_1.2-1.dsc.asc"));
    }

    #[test]
    fn spec_classification() {
        assert_eq!(
            parse_spec("http://x/foo_1.2-1.dsc").unwrap(),
            Spec::Dsc("http://x/foo_1.2-1.dsc".into())
        );
        assert_eq!(
            parse_spec("foo_1.2-1.changes").unwrap(),
            Spec::Changes("foo_1.2-1.changes".into())
        );
        assert_eq!(
            parse_spec("http://x/foo.deb").unwrap(),
            Spec::Url("http://x/foo.deb".into())
        );
        assert_eq!(
            parse_spec("foo=1.2-1").unwrap(),
            Spec::Package {
                name: "foo".into(),
                version: Some("1.2-1".into())
            }
        );
        assert_eq!(
            parse_spec("foo").unwrap(),
            Spec::Package {
                name: "foo".into(),
                version: None
            }
        );
        assert!(parse_spec("!!!").is_err());
    }

    #[test]
    fn package_candidates_pool_layout() {
        let spec = parse_spec("apt=2.6").unwrap();
        let cands = package_dsc_candidates(&spec);
        assert!(cands
            .iter()
            .any(|c| c.contains("pool/main/3/a/apt/apt_2.6.dsc")));
        assert!(cands
            .iter()
            .any(|c| c.contains("pool/contrib/3/a/apt/apt_2.6.dsc")));
        assert!(cands
            .iter()
            .any(|c| c.contains("pool/non-free-firmware/3/a/apt/apt_2.6.dsc")));
        let upper = Spec::Package {
            name: "APT".into(),
            version: Some("2.6".into()),
        };
        assert!(package_dsc_candidates(&upper)
            .iter()
            .any(|c| c.contains("pool/main/3/a/apt/apt_2.6.dsc")));
        // 3-letter name → 3/x prefix
        let spec2 = parse_spec("ed=1.0").unwrap();
        let c2 = package_dsc_candidates(&spec2);
        assert!(c2[0].contains("pool/main/2/ed/ed_1.0.dsc"));
    }

    #[test]
    fn fetch_list_end_to_end() {
        let spec = parse_spec("foo_1.2-1.dsc").unwrap();
        let urls = fetch_list(&spec, Some(DSC), "http://deb/pool/main/f/foo").unwrap();
        assert_eq!(urls.len(), 4);
        assert!(urls.iter().all(|u| u.starts_with("http://deb/pool")));
        // Url spec passes through
        let u = parse_spec("http://x/y.deb").unwrap();
        assert_eq!(fetch_list(&u, None, "").unwrap(), vec!["http://x/y.deb"]);
    }

    #[test]
    fn verify_download_checks_size_and_md5() {
        let dir = std::env::temp_dir().join(format!("sigmaos-dget-verify-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let name = "payload.tar.gz";
        fs::write(dir.join(name), b"dget-download-ok\n").unwrap();

        let good = DscFile {
            section: "Files".into(),
            checksum: "7d5a52d4b4a2c87c2db788faad9c4dec".into(),
            size: 17,
            filename: name.into(),
        };
        assert!(verify_download(&good, &dir).is_ok());

        let bad_sum = DscFile {
            checksum: "0".repeat(32),
            ..good.clone()
        };
        assert!(matches!(
            verify_download(&bad_sum, &dir),
            Err(DgetError::VerifyFailed(_))
        ));

        let bad_size = DscFile {
            size: 1,
            ..good.clone()
        };
        assert!(matches!(
            verify_download(&bad_size, &dir),
            Err(DgetError::VerifyFailed(_))
        ));

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn parse_checksum_fields_prefers_strongest() {
        let text = "\
Format: 3.0 (quilt)
Checksums-MD5:
 d41d8cd98f00b204e9800998ecf8427e 17 foo_1.0-1.dsc
Checksums-SHA1:
 ffb660af9b33b3238b057015d47970f00f708fd9 17 foo_1.0-1.dsc
Checksums-SHA256:
 3b427be271360b1073a6f38482b7628c5c5c445c5e4248e68f9b73dfdb5b8f19 17 foo_1.0-1.dsc
Checksums-BLAKE2:
 00000000000000000000000000000000 17 foo_1.0-1.dsc
";
        let sums = parse_checksum_fields(text).unwrap();
        assert_eq!(sums.len(), 1);
        assert_eq!(sums[0].algo, SumAlgo::Sha256);
        assert_eq!(sums[0].filename, "foo_1.0-1.dsc");
        assert_eq!(sums[0].size, 17);
    }

    #[test]
    fn verify_sumfile_checks_sha256() {
        if Command::new("sha256sum").arg("--version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("sigmaos-dget-sha-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("payload.tar.gz"), b"dget-download-ok\n").unwrap();

        let good = SumFile {
            algo: SumAlgo::Sha256,
            checksum: "3b427be271360b1073a6f38482b7628c5c5c445c5e4248e68f9b73dfdb5b8f19".into(),
            size: 17,
            filename: "payload.tar.gz".into(),
        };
        assert!(verify_sumfile(&good, &dir).is_ok());

        let bad = SumFile {
            checksum: "0".repeat(64),
            ..good.clone()
        };
        assert!(matches!(
            verify_sumfile(&bad, &dir),
            Err(DgetError::VerifyFailed(_))
        ));

        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn verify_signature_accepts_good_and_rejects_tampered() {
        if Command::new("gpg").arg("--version").output().is_err() {
            return;
        }
        let tag = format!("sigmaos-dget-gpg-{}", std::process::id());
        let home = std::env::temp_dir().join(&tag).join("gnupg");
        let work = std::env::temp_dir().join(&tag).join("work");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&work).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let prev = std::env::var_os("GNUPGHOME");
        std::env::set_var("GNUPGHOME", &home);

        let uid = "dget-test <dget@test>";
        let gen = Command::new("gpg")
            .args([
                "--batch",
                "--pinentry-mode",
                "loopback",
                "--passphrase",
                "",
                "--quick-generate-key",
                uid,
                "ed25519",
                "sign",
                "never",
            ])
            .output()
            .unwrap();
        assert!(
            gen.status.success(),
            "keygen: {}",
            String::from_utf8_lossy(&gen.stderr)
        );

        let data = work.join("foo_1.0-1.dsc");
        fs::write(&data, "Format: 3.0 (quilt)\n").unwrap();
        let asc = work.join("foo_1.0-1.dsc.asc");
        let sign = Command::new("gpg")
            .args([
                "--batch",
                "--pinentry-mode",
                "loopback",
                "--passphrase",
                "",
                "--local-user",
                uid,
                "--armor",
                "--detach-sign",
                "-o",
            ])
            .arg(&asc)
            .arg(&data)
            .output()
            .unwrap();
        assert!(
            sign.status.success(),
            "sign: {}",
            String::from_utf8_lossy(&sign.stderr)
        );

        assert!(verify_signature(&asc, &data).is_ok());

        // Strong trust: export the public key into a pinned keyring and
        // verify through gpgv; an unrelated keyring must fail.
        let keys = Command::new("gpg")
            .args(["--batch", "--with-colons", "-k", uid])
            .output()
            .unwrap();
        let fpr = String::from_utf8_lossy(&keys.stdout)
            .lines()
            .find(|l| l.starts_with("fpr"))
            .and_then(|l| l.split(':').nth(9))
            .unwrap()
            .to_string();
        let keyring = work.join("keyring.gpg");
        let export = Command::new("gpg")
            .args(["--batch", "--export", &fpr])
            .output()
            .unwrap();
        assert!(
            export.status.success(),
            "export: {}",
            String::from_utf8_lossy(&export.stderr)
        );
        fs::write(&keyring, &export.stdout).unwrap();
        assert!(verify_signature_trusted(&asc, &data, &keyring).is_ok());

        let empty_keyring = work.join("empty.gpg");
        fs::write(&empty_keyring, b"").unwrap();
        assert!(verify_signature_trusted(&asc, &data, &empty_keyring).is_err());

        fs::write(&data, "Format: 3.0 (quilt)\ntampered\n").unwrap();
        assert!(verify_signature(&asc, &data).is_err());
        assert!(verify_signature_trusted(&asc, &data, &keyring).is_err());

        match prev {
            Some(v) => std::env::set_var("GNUPGHOME", v),
            None => std::env::remove_var("GNUPGHOME"),
        }
        fs::remove_dir_all(std::env::temp_dir().join(&tag)).ok();
    }

    #[test]
    fn malformed_files_row_errors() {
        let bad = "Files:\n not-a-row\n";
        assert!(matches!(parse_files(bad), Err(DgetError::BadFilesRow(_))));
    }

    const SOURCES_INDEX: &str = "\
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

Package: bar
Version: 2.0-1
Directory: pool/main/b/bar
Files:
 5d41402abc4b2a76b9719d911017c592 51200 bar_2.0.orig.tar.xz
";

    #[test]
    fn parse_sources_index_stanzas() {
        let entries = parse_sources_index(SOURCES_INDEX).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].package, "foo");
        assert_eq!(entries[0].version, "1.0-1");
        assert_eq!(entries[0].directory, "pool/main/f/foo");
        assert_eq!(entries[0].files.len(), 2);
        assert_eq!(entries[2].package, "bar");
    }

    #[test]
    fn resolve_sources_picks_newest_version() {
        let entries = parse_sources_index(SOURCES_INDEX).unwrap();
        let spec = parse_spec("foo").unwrap();
        let resolved = resolve_sources(&entries, &spec).unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].version, "1.2-1");
    }

    #[test]
    fn resolve_sources_exact_version_and_missing() {
        let entries = parse_sources_index(SOURCES_INDEX).unwrap();
        let exact = parse_spec("foo=1.0-1").unwrap();
        let resolved = resolve_sources(&entries, &exact).unwrap();
        assert_eq!(resolved.len(), 1);
        assert_eq!(resolved[0].version, "1.0-1");

        let missing = parse_spec("baz").unwrap();
        assert!(resolve_sources(&entries, &missing).unwrap().is_empty());
        let wrong_version = parse_spec("foo=9.9-1").unwrap();
        assert!(resolve_sources(&entries, &wrong_version)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn resolve_sources_rejects_non_package_spec() {
        let entries = parse_sources_index(SOURCES_INDEX).unwrap();
        let url = parse_spec("http://example.invalid/foo").unwrap();
        assert!(matches!(
            resolve_sources(&entries, &url),
            Err(DgetError::BadSpec(_))
        ));
    }

    #[test]
    fn source_urls_use_directory_and_dsc_last() {
        let entries = parse_sources_index(SOURCES_INDEX).unwrap();
        let urls = source_urls("https://deb.debian.org/debian", &entries[1]);
        assert_eq!(urls.len(), 3);
        assert!(urls[0].contains("/pool/main/f/foo/foo_1.2.orig.tar.gz"));
        assert!(urls[1].contains("/pool/main/f/foo/foo_1.2-1.dsc"));
        assert!(urls[2].contains("/pool/main/f/foo/foo_1.2-1.dsc.asc"));
        assert_eq!(
            urls.last().unwrap().rsplit('/').next().unwrap(),
            "foo_1.2-1.dsc.asc"
        );
    }

    #[test]
    fn debian_version_ordering() {
        use std::cmp::Ordering::*;
        assert_eq!(compare_debian_versions("1.0-1", "1.2-1"), Less);
        assert_eq!(compare_debian_versions("1.2-1", "1.0-1"), Greater);
        assert_eq!(compare_debian_versions("1:1.0-1", "2.0-1"), Greater);
        assert_eq!(compare_debian_versions("1.0~beta-1", "1.0-1"), Less);
        assert_eq!(compare_debian_versions("1.0-1", "1.0-2"), Less);
        assert_eq!(compare_debian_versions("2:1.0", "10:1.0"), Less);
    }
}
