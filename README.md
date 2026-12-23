# SigmaOS-dget

Category: packaging
Kind: library
Language: Rust

`dget`-compatible Debian source-package fetcher model (devscripts).
Parses dget specs — URLs, `.dsc`/`.changes` files, `pkg=version`, bare
`pkg` — extracts the `Files:` member list from `.dsc`/`.changes`
deb822 content, and produces the ordered download URL list (descriptor
last, followed by detached `.asc` signatures). With `--sources=FILE`, `pkg`/`pkg=version` resolve through a
Debian `Sources` index (plain or `.gz`/`.xz`/`.bz2`/`.lzma`), choosing
the newest Debian-policy version for bare `pkg` and emitting pool URLs
from each stanza's `Directory` + `Files:`. Without `--sources`,
`pkg`/`pkg=version` specs still emit first-letter pool candidates
(`1`/`2`/`3/x`/`x`) across `main`/`contrib`/`non-free`/`non-free-firmware`.

## Usage

```sh
dget foo_1.2-1.dsc [--base=URL]   # enumerate Files: downloads
dget http://x/y.deb               # pass-through URL
dget foo=1.2-1                    # pool candidates
dget --sources=Sources.gz foo     # resolve newest foo via Sources index
dget --sources=Sources.xz foo=1.2-1
dget -d foo_1.2-1.dsc             # download Files: members into cwd
dget -d --keyring=debian.gpg foo_1.2-1.dsc   # gpgv pinned-keyring checks
```

`-d`/`--download` fetches every resolved URL into the current directory
using `curl` (with `--retry`), falling back to `wget` when curl is absent.
Relative pool candidates are resolved against `--base` (default
`https://deb.debian.org/debian`) before download. For local
`.dsc`/`.changes` specs, downloaded members are verified after fetching:
`Checksums-SHA512`/`SHA256`/`SHA1`/`MD5` fields are preferred (strongest
algorithm per file wins) with `Files:` MD5 as fallback, and any
downloaded `.asc` detached signatures over `.dsc`/`.changes` members
are checked with `gpg --verify`. Passing `--keyring=FILE` (or
`SIGMAOS_GPG_KEYRING`) switches signature checks to `gpgv` against that
pinned keyring, so only keys you trust can validate `.asc` files.

## Packaging

`scripts/build-deb.sh` builds the binary with cargo and packs it as
`sigmaos-dget_<ver>_<arch>.deb` via `dpkg-deb` for the SigmaOS Debian
overlay (`SigmaOS-pkgs-deb`, suite `trixie-sigmaos`). The binary
installs as `/usr/bin/sigmaos-dget` — deliberately **not**
`/usr/bin/dget` — so the package cannot collide with the devscripts
`dget` in the Debian archive. `tests/build-deb.sh` verifies the
package. Flags: `--debug`, `--output=DIR`, `--version=VER`
(default `0.1.0-1` from `Cargo.toml`, override via
`SIGMAOS_DGET_DEB_VERSION`).

## Library

`parse_spec`, `parse_files`, `download_urls`, `package_dsc_candidates`,
`parse_sources_index`, `resolve_sources`, `source_urls`,
`compare_debian_versions`, `read_sources_index`, `fetch_list`,
`verify_download`, `verify_sumfile`, `verify_signature`,
`verify_signature_trusted`, `parse_checksum_fields`, `Spec`, `DscFile`,
`SumFile`, `SumAlgo`, `SourceEntry`.

## What's next

- Declared next milestone: debian-archive-keyring default keyring; remaining devscripts option parity
- Regression-watch: keep parity audits green, respond to fleet issues, and document behavior changes in `wiki/`.
- Agent entry points: `AGENTS.md` (rules), `STATUS.md` (current state + fleet connections), `COMPONENT.toml` (contract), `wiki/` (full docs).

## See Also

- SigmaOS-apt-ftparchive — index generation
- SigmaOS-debootstrap — base-system construction
- SigmaOS-uscan — debian/watch scanner
