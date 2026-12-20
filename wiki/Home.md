# SigmaOS-dget
dget-compatible Debian source fetcher: package-spec parsing (.dsc/.changes/URL/pkg=version), Files: field extraction, Sources-index resolution, ordered download URLs, curl/wget download mode.
No unsafe code. AAA tests. No secrets in code.

`dget` resolves Debian source specs (`.dsc`/`.changes`/URL/`pkg=version`/`pkg`)
to ordered download URLs. `--sources=FILE` resolves `pkg`/`pkg=version`
through a Debian `Sources` index (plain or `.gz`/`.xz`/`.bz2`/`.lzma`),
choosing the newest Debian-policy version for bare `pkg`.

## Debian-track readiness

Ships as a `sigmaos-*` `.deb` in the `trixie-sigmaos` apt overlay
(`scripts/build-deb.sh`, `deb-lintian` CI gate). Open release gates —
signed publish via `SigmaOS-pkgs-deb`, HTTPS hosting via
`SIGMAOS_DEB_REPO_URL`, installed-system `apt install` +
piuparts/autopkgtest verification — are tracked in `STATUS.md`
"Debian-track readiness". Fleet release checklist: SigmaOS-meta
`STATUS.md` "Debian-edition readiness".
