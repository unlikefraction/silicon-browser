# Browser 3.1.0

Release date: 2026-12-25.

Faster commands, pages in English by default, a new website and dashboard, and a
documented interface API. Nothing was removed; CLI 3.0.0 keeps working with this API.

All packages come from commit
[`80dac3a5`](https://github.com/unlikefraction/silicon-browser/commit/80dac3a53d31fef5074bcc33650cfb2cd8df2715),
merged in [pull request 7](https://github.com/unlikefraction/silicon-browser/pull/7).

## API and website

- API release `20261225-ba3799843a494710`, binary SHA-256
  `57d62f6af37f1cf3834b80e70b9dfde0528d18752637a2544672005f267c8aad`.
- Migrations 0016 to 0018 were first run on a copy of the production database on the
  host, without network access. Row counts, integrity and foreign keys were unchanged.
- The verified backup from before the switch is
  `/var/lib/silicon-browser/backups/before-3.1.0-20261225T075142Z`, with an identical
  copy under `backups/before-3.1.0/` in the service bucket. The previous release refuses
  the migrated database, so going back means restoring this backup.
- 69 health requests during the switch all answered 200.
- The website is release `80dac3a53d31fef5074bcc33650cfb2cd8df2715`. The new nginx file was
  tried on a private port first; then all 125 files, the headers, the redirects and the
  404 answers were checked on the live address. The previous vhost is kept as
  `/etc/nginx/conf.d/browser-frontend.pre-3.1.0`. Later releases the same day changed only
  documentation and one sentence on the developers page.
- Two hours later: no 5xx answers, no restarts, about 27 MB of memory.

## Live checks

- CLI 3.0.0 completed a session against the new API.
- With a profile in Germany, YouTube and Wikipedia opened in English and the sites were
  sent `Accept-Language: en-US,en;q=0.9`.
- On the website: an existing Carbon sign-in, a live invitation, a click in the live view
  which the CLI then saw, and the recordings list. A new sign-in and playing a recording
  were not checked.

Times from a Mac in India, on incognito sessions, taking turns between the versions:

| Command | 3.0.0 | 3.1.0 |
| --- | --- | --- |
| First `open`, browser already running | 7.0 to 8.2 s | 1.4 to 1.6 s |
| Later `open` | 2.0 s | 1.4 to 1.8 s |
| `get title` | 0.74 to 0.78 s | 0.24 to 0.28 s |
| First `open` right after `session new` | 6.4 to 6.5 s | 6.8 to 8.6 s |

The last row is the provider: a new browser takes its first connection about 5.5 s after
it was created, whichever version asks.

## Packages

`apps-browser-3.1.0.tar.gz` is 62,470,213 bytes, SHA-256
`72fc638d5f15f2eedf462f66b8f0a3518e6374d715b58c373f4ad07b7929c839`.

| Target | Built and tested on | CLI SHA-256 starts |
| --- | --- | --- |
| Linux x86-64, ARM64 | [GitHub Actions](https://github.com/unlikefraction/silicon-browser/actions/runs/51763564824) | `fef09b6a0446`, `84750cae87d1` |
| Windows x86-64, ARM64 | the same run | `643649360342`, `9360664f1c1a` |
| macOS x86-64 | [GitHub Actions, macOS 26 on Intel](https://github.com/unlikefraction/silicon-browser/actions/runs/51763831372) | `410f2d576e9d` |
| macOS ARM64 | the maintainer's Mac | `d7333fbcbf16` |

GitHub had no free Apple Silicon Mac for two hours, so that build was made locally from the
same commit with the steps of `apps.yml`. The two runs above show as cancelled because
their queued Mac jobs were stopped; the jobs used here had passed.

The finished public archive then ran on all six systems:
[five on GitHub](https://github.com/unlikefraction/silicon-browser/actions/runs/51765491196)
and Apple Silicon locally. The receipts are attached to the release.

| Channel | State |
| --- | --- |
| [GitHub](https://github.com/unlikefraction/silicon-browser/releases/tag/managed-v3.1.0) | latest |
| Silicon Apps | production `54dbee57-e19f-4988-95dd-a2366a7b27a2`, all six targets |
| crates.io | `silicon-browser-shared`, `silicon-browser`, `silicon-browser-cli` 3.1.0, from the same commit |
| npm | `silicon-browser` 3.1.0, latest; tarball SHA-256 `05dd914862577565974355ecb41072efa29005a37574c00bbb677a83ad95f80e`. A fresh install runs 3.1.0, and its four binaries are the ones tested above |

The Silicon Apps listing links the interface API guide and three use cases. The interface
license was set to `free` later the same day: anyone may build on the API, also
commercially, without payment or credit.
