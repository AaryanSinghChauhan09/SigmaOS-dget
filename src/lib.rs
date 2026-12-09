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

/// Errors parsing dget arguments or control files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DgetError {
    /// Argument wasn't a recognized spec.
    BadSpec(String),
    /// Control file missing `Files:` field.
    NoFilesField,
    /// Malformed `Files:` row.
    BadFilesRow(String),
}

impl std::fmt::Display for DgetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadSpec(s) => write!(f, "cannot parse package spec {s:?}"),
            Self::NoFilesField => write!(f, "control file has no Files: field"),
            Self::BadFilesRow(s) => write!(f, "malformed Files row: {s:?}"),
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

/// Parse `.dsc` or `.changes` content into file entries.
///
/// `.dsc`: single `Files:` field, rows `<md5> <size> <name>`.
/// `.changes`: multiple `<pkg>_*.changes`-style fields — each stanza field
/// named after a binary package contains the same row format. We treat
/// every multiline `checksum size name` block as a file list.
pub fn parse_files(text: &str) -> Result<Vec<DscFile>, DgetError> {
    // Split into deb822-ish fields: `Key:` lines + indented continuations.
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

    let mut out = Vec::new();
    for (key, value) in &fields {
        // Only the `Files:` field lists archive members in both .dsc and
        // .changes (Checksums-* fields would double-count).
        if !key.eq_ignore_ascii_case("files") {
            continue;
        }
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
                section: key.clone(),
                checksum: sum.to_string(),
                size,
                filename: name.to_string(),
            });
        }
    }
    if out.is_empty() {
        return Err(DgetError::NoFilesField);
    }
    Ok(out)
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
    // .dsc/.changes last.
    names.sort_by_key(|n| n.ends_with(".dsc") || n.ends_with(".changes"));
    names.iter().map(|n| format!("{base}/{n}")).collect()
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
    ["main", "contrib", "non-free"]
        .iter()
        .map(|c| format!("pool/{c}/{prefix}/{name}/{file}"))
        .collect()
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
        assert_eq!(urls.len(), 3);
        assert!(urls[0].ends_with("foo_1.2.orig.tar.gz"));
        assert!(urls[1].ends_with("foo_1.2-1.debian.tar.xz"));
        assert!(urls[2].ends_with("foo_1.2-1.dsc")); // .dsc last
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
        // 3-letter name → 3/x prefix
        let spec2 = parse_spec("ed=1.0").unwrap();
        let c2 = package_dsc_candidates(&spec2);
        assert!(c2[0].contains("pool/main/2/ed/ed_1.0.dsc"));
    }

    #[test]
    fn fetch_list_end_to_end() {
        let spec = parse_spec("foo_1.2-1.dsc").unwrap();
        let urls = fetch_list(&spec, Some(DSC), "http://deb/pool/main/f/foo").unwrap();
        assert_eq!(urls.len(), 3);
        assert!(urls.iter().all(|u| u.starts_with("http://deb/pool")));
        // Url spec passes through
        let u = parse_spec("http://x/y.deb").unwrap();
        assert_eq!(fetch_list(&u, None, "").unwrap(), vec!["http://x/y.deb"]);
    }

    #[test]
    fn malformed_files_row_errors() {
        let bad = "Files:\n not-a-row\n";
        assert!(matches!(parse_files(bad), Err(DgetError::BadFilesRow(_))));
    }
}
