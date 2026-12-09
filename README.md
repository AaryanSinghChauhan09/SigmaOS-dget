# SigmaOS-dget

Category: packaging
Kind: library
Language: Rust

`dget`-compatible Debian source-package fetcher model (devscripts).
Parses dget specs — URLs, `.dsc`/`.changes` files, `pkg=version`, bare
`pkg` — extracts the `Files:` member list from `.dsc`/`.changes`
deb822 content, and produces the ordered download URL list (descriptor
last). `pkg`/`pkg=version` specs emit Debian pool candidates using the
first-letter prefix rules (`1`/`2`/`3/x`/`x`) across
`main`/`contrib`/`non-free`.

## Usage

```sh
dget foo_1.2-1.dsc [--base=URL]   # enumerate Files: downloads
dget http://x/y.deb               # pass-through URL
dget foo=1.2-1                    # pool candidates
```

## Library

`parse_spec`, `parse_files`, `download_urls`, `package_dsc_candidates`,
`fetch_list`, `Spec`, `DscFile`.

## See Also

- SigmaOS-apt-ftparchive — index generation
- SigmaOS-debootstrap — base-system construction
- SigmaOS-uscan — debian/watch scanner
