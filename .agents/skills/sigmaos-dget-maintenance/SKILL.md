---
name: sigmaos-dget-maintenance
description: "Maintain SigmaOS-dget (packaging): dget-compatible Debian source fetcher: spec parsing (.dsc/.changes/URL/pkg=version), Files: extraction, Sources-index resolution, ordered URLs, -d/--download via curl/wget, Checksums-*/Files: verification, .asc verification via gpg + gpgv keyring"
---

# SigmaOS-dget Maintenance & Parity Skill

Use this skill whenever modifying `SigmaOS-dget` code, manifests, tests, or documentation.

## 1. Current Component Status (Observed)

- **Component:** `SigmaOS-dget` · **Version:** `0.1.0` · **Category:** `packaging` · **Maturity:** `stable`
- **Primary Language:** `Rust` · **Source Files:** 3 (`src/lib.rs`, `src/main.rs`, `tests/cli.rs`; 967 total lines) · **Dedicated Test Files:** 1
- **Rust Safety Guard (`#![forbid(unsafe_code)]`):** Yes
- **Provides:** `dget`, `sigmaos-dget`
- **Depends On:** None declared
- **Test Evidence:** cargo test: 18 unit + 3 CLI integration tests green (incl. real file:// download, Checksums-*/Files: verification, gpg + gpgv keyring verification); `tests/build-deb.sh` green — dpkg-deb pack installs as `/usr/bin/sigmaos-dget` (never `/usr/bin/dget`, devscripts collision); clippy -D warnings clean; fmt clean
- **Next Milestone:** debian-archive-keyring default keyring; remaining devscripts option parity

## 2. Source of Truth

- `COMPONENT.toml`: component contract (`provides`, `depends_on`), version, and maturity.
- `STATUS.md` & `wiki/`: current working status, connections, and dated roadmap.
- `tools-sigmaos.sh`: fleet interconnect hook.
- Key source files: `src/lib.rs`, `src/main.rs`

## 3. Domain Rules & Open-Source OS Parity (Package Management & Distro Parity)

- **Competitor Parity Benchmarks (Internal Reference Only):** Arch pacman/libalpm + AUR, Debian dpkg/apt/deb822, NixOS declarative manifests, Fedora dnf, openSUSE zypper, FreeBSD pkg.
- **SigmaOS Core Mandates:**
  - **No Demo & No Stub:** ship real, tested code; never leave `todo!()` or dummy outputs.
  - **SigmaOS Identity Only:** never leak upstream/external project names into shipped code, comments, or UI. Maintain `GPL-3.0-or-later`.
  - **SOLID, GRASP & Systems Discipline:** Single Responsibility, Interface Segregation, Separation of Mechanism & Policy, Fail-Fast, Secure Defaults, DRY/KISS/YAGNI.
  - **Git & Security Hygiene:** single `main` branch (feature branches only for isolated tests, merged after passing), zero hardcoded secrets, no stale tags/releases.
- **Domain-Specific Rules:**
  - Validate package names, versions, architectures, and archive paths; reject `/` or `..` path traversal and untrusted symlinks.
  - Never bypass cryptographic signature or checksum verification by default.
  - Use atomic temp-file + fsync + rename for package database and state mutations with RAII rollback on error.
  - Preserve `sigmaos-pm` dispatcher compatibility and fallback bridges across Arch/Debian/RHEL/SUSE/Nix/BSD.

## 4. Known Gaps & Competitor Parity Checklist

- [ ] Verify lockfile/manifest parsing, checksum validation, and failure-path tests.
- [ ] Maintain CLI flag parity (`--dry-run`, `--arch`, `--json`, `-h/--help`).
- [ ] Keep `COMPONENT.toml` `[contract]` `provides`/`depends_on` synced with `SigmaOS/COMPONENTS.toml`.
- [x] Add `tests/` integration tests using Arrange-Act-Assert (AAA) and FIRST principles.

## 5. Mandatory Verification Gate

Run these checks before committing or marking any change done (never report a check as passing unless run on the final tree):

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo build
cargo test
```

When `[contract]` (`provides` or `depends_on`) changes, also run `make verify` in `SigmaOS`.
