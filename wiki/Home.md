# SigmaOS-dget
SigmaOS component. GPL-3.0-or-later. Rolling release.
No unsafe code. AAA tests. No secrets in code.

`dget` resolves Debian source specs (`.dsc`/`.changes`/URL/`pkg=version`/`pkg`)
to ordered download URLs. `--sources=FILE` resolves `pkg`/`pkg=version`
through a Debian `Sources` index (plain or `.gz`/`.xz`/`.bz2`/`.lzma`),
choosing the newest Debian-policy version for bare `pkg`.
