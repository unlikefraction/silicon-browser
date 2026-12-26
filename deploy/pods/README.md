# Browser's backend as pods

Last updated: 2026-12-26

A pod is one running copy of the server in its own small box. Copies start and stop at any moment, so a copy
keeps nothing for itself: all records are in Postgres, all videos are in S3.

| File | What it is |
|---|---|
| `Dockerfile` | The image: `/server`, `/move-data`, certificates, and nothing else. No shell, no Node |
| `deploy/pod.yaml` | What the server needs: settings, secrets, rights, size |
| `deploy/pods/test.sh` | Runs all tests against a finished image |
| `deploy/pods/two-copies.sh` | One copy with its restarts, two copies together, and the move of old records |
| `deploy/pods/api-test.sh` | Calls every API route on two copies |
| `deploy/pods/stand-ins.py` | Plays Accounts, Browser Use, TinyFish, S3 and Lambda for tests |
| `crates/move-data` | Copies the old SQLite records to Postgres, once |

## Test an image

You need Docker, and nothing else:

    docker build --tag tos-browser-pod .
    bash deploy/pods/test.sh tos-browser-pod

It starts Postgres 18, stand-ins for all outside services and the server with a read-only disk, prints one line for
each check and removes everything again. At the end it gives separate results for one copy, two copies and the API.
It ends with 0 only if all of them ran and passed. `--quick` after the name leaves out what the API test only sees by
waiting. It also uses the released `browser` commands named in `test.sh`, which come from npm.

GitHub does the same, and runs all Rust tests, for every pull request and every push to `main` that changes the
backend (`.github/workflows/backend.yml`). After a merge the shared workflow deploys the image it has just tested, but
only while the variable `SILICON_DEPLOYS` is `on`.

## Several copies

One copy is normal, and up to 6 run when there is much to do. An update starts the new copy next to the old one, so
nobody notices it. The old copy then has 180 seconds to finish what it is doing, and leaves at once when that is done.

**During an update two versions use one database.** So a migration may only add what the version before it does not
mind. Take something away in a later update, when no copy uses it any more.

What the copies share in Postgres, so that nothing happens twice and nothing is billed twice:

- who stops a browser, and who finishes a start which was cut off,
- the keys which make a repeated request safe: one key makes one browser, on whichever copy,
- one browser at a time for each profile,
- the requests to TinyFish in the last minute, and keys which TinyFish told us to leave alone for a while,
- sign-ins which are under way, and sign-in tokens which were used,
- who keeps the language of a browser's pages, and who stores a recording.

What each copy keeps in its own memory. Losing it, or having it six times, only makes a limit softer or an answer a
little older:

- **Who somebody is, for 15 seconds.** A message from Accounts clears it on all copies at once. If a copy misses the
  message, the 15 seconds are the most.
- **The queue for searches and fetches.** Each copy takes turns between people by itself, so somebody whose requests
  reach several copies gets more turns. The limit of requests to TinyFish still counts for all copies together.
- **How many browsers our account at Browser Use may run,** for one minute. It is only shown, never used to decide.
- The server's own sign-in at AWS, and its API description.

## Commands

- `/server migrate` prepares the database. Run it once before each update, not from every copy.
- `/server serve` is the server, on port 8080. `/healthz` says that it runs, `/readyz` that its database answers.
- `/move-data --from /path/old.db` copies the old records, `--check` only compares.

## Move the old records

1. `/server migrate` on an empty Postgres database.
2. Stop the old server. Records written after the copy would stay behind, and `move-data` stops when it notices that.
3. `SB_DATABASE_URL=postgres://... /move-data --from /path/old.db`
4. It prints a line with the count and SHA-256 of each table when both sides are equal, and ends with 0. After an
   error nothing was copied, because it all happens in one transaction. Only if the connection breaks at the very
   last moment, it says that it does not know. Then run it again.
5. Only then start the new server. If it runs earlier, it writes records of its own, and `move-data` stops at the first
   one. Then take a new empty database.

What to know:

- The old file is never changed. Best is to give a copy made with SQLite's own `.backup`: it is one complete file, and
  its folder may be read-only.
- The image has no shell. Mount the folder with the file. User 65532 must be allowed to read it.
- If you give the server's own file, run `move-data` as the user that owns it. SQLite puts two small files next to it
  (`-shm`, `-wal`), and if they belong to another user, the old server may not open its database again.
- If there is a `-wal` file next to the old file, it belongs to it. Copying only the main file loses records.
- Running it again is safe. It adds what is missing, and never changes or deletes a row in Postgres. A row that is
  different, or that only Postgres has, stops it. So it fails after the new server has started: that one writes too.
- An error names the table, the column and the row, counted in the order of the primary key. It never prints a value.
  Find row 3 with `SELECT ... ORDER BY the key LIMIT 1 OFFSET 2`.
- Encrypted values are copied as they are, and the program asks for no key. **The final pods need exactly the same
  `SB_ENCRYPTION_KEY` as the old server.** With another key the saved links and running browsers cannot be read any
  more. A practice copy may have another key.
- There are no files to move. The server never kept files on its disk: paths and links in old recordings are places in
  Briefcase, and today's videos are in S3 already.

## What the server does by itself

It looks every 15 seconds, and one copy does each piece of work for all:

- stops browsers at Browser Use whose time is over,
- finishes or cleans up profiles and browsers whose start was interrupted,
- asks Browser Use for the link of a new recording, and asks the function in `SB_RECORDINGS_COMPRESSOR` to store it.

So a copy of the real records with the real keys would stop the browsers of real people. A practice copy has no way
out to the internet and these settings instead of the real ones:

- `SB_PRACTICE_COPY`: `true`. The server then calls no provider, opens no browser, runs no timer and reads no stored
  secret. What needs one of them answers 503. `SB_RECORDINGS_BUCKET` is ignored.
- `BROWSER_USE_API_KEY`, `TINYFISH_API_KEYS` and `SB_RECORDINGS_COMPRESSOR`: the word `practice`. With anything else
  the server does not start, so a real key cannot get in by mistake.

## What surprises people

- **A copy starts without Accounts.** `/readyz` only asks the database, so it says nothing about Accounts.
- **A database belongs to one Accounts.** The server saves its name in `accounts_issuer`. With another Accounts it
  signs nobody in and logs why.
- **Storing one video can take 15 minutes**, and a stopping copy does not wait for it. The work is claimed for 20
  minutes; after that another copy looks whether the video has arrived, and only asks again if not.
- **A fetch of many addresses can take minutes** (`POST /api/v1/fetch` takes up to 1,000). After 15 seconds the server
  sends a space now and then, so that nobody on the way ends the connection. A stopping copy waits for the pages it
  is loading as long as it may, then answers with what it has and marks the others as not loaded.
- **At most 5 connections to Postgres per copy**, and one of them only listens to messages. Change it with
  `SB_DATABASE_CONNECTIONS`.
- **The connection to Postgres is encrypted and checked.** The address ends with
  `?sslmode=verify-full&sslrootcert=/certificates/rds.pem`, for the server and for `/move-data`. With a wrong
  certificate or a wrong name nothing starts.
- **Plain http works only for 127.0.0.1.** That is why the test puts all containers into one network.

## Known gaps

- S3 and Lambda were only tried with stand-ins. The server signs its requests to AWS itself, so look at the first
  stored video after going live.
- A long fetch was not yet tried through the load balancer in front of the pods.

## Numbers

Measured on 26 December 2026 with GitHub's ARM machines:

- The image has 54 MB. A copy with nothing to do uses 4 MB of memory.
- `move-data` copied and compared 201,000 rows (90 MB) in 20 seconds with 8 MB of memory. Try it again with
  `bash deploy/pods/two-copies.sh IMAGE move 20000`.
