# Browser 3.2.0

Release date: 2026-12-25.

Recordings are now compressed and kept by Browser itself, people log in with one button that
goes to Silicon Accounts, and the CLI can ask for an archived recording. Nothing was
removed; CLI 3.1.0 keeps working with this API.

## Login

- The website has one button, "Log in with Silicon Accounts"
  ([pull request 11](https://github.com/unlikefraction/silicon-browser/pull/11)). People come
  back to the page they started from.
- Browser's sign-in configuration in Silicon Accounts went from version 2 to 3: Google, Apple
  and phone were turned on beside email and passkey. To go back, turn those three off.
- On the live site, signed out: the button opens Accounts in the same tab, Google and Apple
  open their own pages, and a code from another attempt is refused. A complete sign-in by a
  person was not checked.

## Recordings

Merged in [pull request 12](https://github.com/unlikefraction/silicon-browser/pull/12). How it
works is in [the deployment guide](../DEPLOYMENT.md#recordings).

- API release `20261225-3d651be966a3da0e`, built from commit `1244d657`, binary SHA-256
  `31a072bd80e67dcd6f45d965e5ca51580115d1a2d286481cec933b9d464ab928`.
- Migration 0019 was first run on a copy of the production database on the host. It took 3 ms;
  row counts, integrity and foreign keys were unchanged.
- The verified backup from before the switch is
  `/var/lib/silicon-browser/backups/before-recordings-20261225T134611Z`, with an identical
  cloud copy. The previous release refuses the migrated database, so going back means
  restoring this backup.
- 60 health requests during the switch all answered 200.
- The bucket and the function are in the stack `silicon-browser-recordings`. The API's machine
  can read, link and ask for archived videos. It was refused when it tried to write or delete.

| Real recording | Before | After |
| --- | --- | --- |
| 12.8 minutes, news pages | 22.3 MB | 1.1 MB |
| 20.9 minutes | 12.9 MB | 0.5 MB |
| 120.0 minutes, busy; the slowest, 223 s to compress | 64.2 MB | 1.4 MB |
| 120.1 minutes, a page which did not move | 4.0 MB | 8 KB |

- The first 17 sessions to end after the switch were all stored, on average 28 seconds later.
- Within 80 minutes every recording the provider still had was stored: 438 videos,
  35.2 hours, 32 MB. None had to be stored uncompressed. 382 older ones were already gone;
  the provider keeps them for 8 to 10 days.
- CLI 3.2.0 from npm, signed in: it listed the recordings, downloaded a stored one at full
  length, and refused a request for one which is gone. A new session's recording could be
  watched 27 seconds after the session ended.
- An archive request was accepted for a test video. Its return, up to 48 hours later, was not
  yet seen.

Browser was moved to another server at 14:35 UTC that day, in separate work. The backup path
and the health check above are from the server before it. The two CLI checks ran after the
move.

## Packages

All packages come from commit
[`d075e179`](https://github.com/unlikefraction/silicon-browser/commit/d075e179904ff45357198e88b47c0462027f080b),
merged in [pull request 13](https://github.com/unlikefraction/silicon-browser/pull/13).

`apps-browser-3.2.0.tar.gz` is 62,494,145 bytes, SHA-256
`010bcf727a33c74bfa97d64f542049e41f78ee0889bf5b600bb41b6d9113cb92`.

| Target | Built and tested on | CLI SHA-256 starts |
| --- | --- | --- |
| Linux x86-64, ARM64 | [GitHub Actions](https://github.com/unlikefraction/silicon-browser/actions/runs/51796342328) | `7ad86b415248`, `89b63bf97682` |
| Windows x86-64, ARM64 | the same run | `3ce5cb081d0e`, `9c0a3def8655` |
| macOS x86-64, ARM64 | [GitHub Actions, macOS 26](https://github.com/unlikefraction/silicon-browser/actions/runs/51796486636) | `82cbece245d9`, `6d741988244c` |

The finished public archive then ran on all six systems:
[five on GitHub](https://github.com/unlikefraction/silicon-browser/actions/runs/51798298713)
and Apple Silicon on the maintainer's Mac. The receipts are attached to the release.

| Channel | State |
| --- | --- |
| [GitHub](https://github.com/unlikefraction/silicon-browser/releases/tag/managed-v3.2.0) | latest |
| crates.io | `silicon-browser-shared`, `silicon-browser`, `silicon-browser-cli` 3.2.0, from the same content |
| npm | `silicon-browser` 3.2.0, latest; tarball SHA-256 `4650820e32ac710d3060e4a4f1d811da4c672206b4183c69c349b76a020947bd`. A fresh install runs 3.2.0, and its four binaries are the ones tested above |
| Silicon Apps | production `9fdd17f8-2790-48ca-bb99-aa77875ecdcc`, all six targets. A fresh install runs 3.2.0 |
