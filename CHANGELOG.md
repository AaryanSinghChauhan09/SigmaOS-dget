# Changelog

## Unreleased

### Added

- ship changelog.Debian.gz in .deb payload (2026-12-20, `1c37379`)
- dpkg-deb packaging for the SigmaOS Debian overlay (2026-12-19, `c7addbc`)
- add gpgv pinned-keyring signature verification (2026-12-19, `fd589f9`)
- support Checksums-* fields with strongest-algo verification (2026-12-19, `13ec818`)
- verify detached .asc signatures after -d downloads (2026-12-19, `2fa9094`)
- verify Files: size+MD5 checksums after -d downloads (2026-12-19, `f6af676`)
- add -d/--download mode via curl/wget (2026-12-19, `545873f`)
- emit detached .asc signature URLs (2026-12-19, `6b3a298`)
- resolve package specs from Debian Sources index (2026-12-19, `3b4ca42`)

### Fixed

- strip ELF payload and repair changelog test (2026-12-20, `80dcfa1`)
- reference common-licenses/GPL-3 in copyright (2026-12-20, `dadafea`)
- lowercase package names in pool candidates (2026-12-19, `81739fb`)
- include non-free-firmware in pool candidates (2026-12-19, `b93e54f`)

### Changed

- Initial component: SigmaOS-dget (2026-12-09, `8d4b053`)
