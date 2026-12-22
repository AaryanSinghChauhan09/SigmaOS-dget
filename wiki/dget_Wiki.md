# SigmaOS-dget Component Wiki

dget-compatible Debian source fetcher: package-spec parsing (.dsc/.changes/URL/pkg=version), Files: field extraction, Sources-index resolution, ordered download URLs, curl/wget download mode

## Overview

SigmaOS-dget is a SigmaOS component. **Kind:** library · **Category:** packaging

**Provides:** `dget`, `sigmaos-dget`

**Depends on:** (none)

**License:** GPL-3.0-or-later · **Maturity:** stable

**Test evidence:** cargo test: 18 unit + 3 CLI integration tests green (incl. real file:// download, Checksums-*/Files: verification, gpg + gpgv keyring signature verification); tests/build-deb.sh: dpkg-deb pack + --help + version override; clippy -D warnings clean; fmt clean

## Engineering principles

SigmaOS components follow fleet-wide rules: single responsibility,
fail-fast errors, secure defaults, SOLID/GRASP, DRY/KISS/YAGNI,
AAA + FIRST testing, SigmaOS identity only, GPL-3.0-or-later, and
`#![forbid(unsafe_code)]` outside kernel/driver modules.

## Development & verification

Run the build/test/lint gates before committing:

```sh
cargo build
cargo test
cargo clippy -- -D warnings
cargo fmt --check
```

See `AGENTS.md` and `COMPONENT.toml` for the full contract and agent rules.

## Roadmap

**Next milestone:** debian-archive-keyring default keyring; remaining devscripts option parity

## See Also

- [Home](Home.md)
- [SigmaOS connector](https://github.com/AaryanSinghChauhan09/SigmaOS) — fleet registry and hub

---

*This page summarizes registry metadata; implementation details are established from the component repository's source, CI, and release evidence.*
