# LearnQuiz Gemini on Dragon/Enhance

**Planned for 7 January 2027. No deployment has been performed.** CI checks the code and builds the frontend. It has no production credentials or deploy step. Use a separate manual release from this repository only.

**Emergency stop.** Disable automatic restarts and stop the persistent app. To keep accounts working without paid previews, remove `GEMINI_API_KEY` from its environment, set `GEMINI_GLOBAL_DAILY_CENTS=0`, then start one fresh process. Confirm the offline preview state on a new page load. Already submitted calls may still be billed. If the key may have leaked, revoke it at the provider immediately and review usage before issuing a replacement.

## Build off-host

Use a fresh checkout of the reviewed, green commit in a clean Ubuntu 24.04 builder matching the container architecture. Use Rust 1.99.0, Node.js 24 with npm, a C/C++ toolchain, CMake, pkg-config and binutils. Keep the builder free of runtime secrets and previous Cargo outputs. Run in Bash from the repository root with the default Cargo target directory.

```bash
set -euo pipefail
revision=$(git rev-parse HEAD)
npm ci
npm run build
test -s public/assets/app.js
test -s public/assets/app.css
cargo +1.99.0 build --release --locked
bin=target/release/learnquiz-gemini
file "$bin"
glibc=$(readelf --version-info "$bin" | grep -oE 'GLIBC_[0-9.]+' | sort -Vu | tail -1)
echo "$glibc"
dpkg --compare-versions "${glibc#GLIBC_}" le 2.39
tar -czf "$revision.tar.gz" -C target/release learnquiz-gemini -C ../.. public/assets
sha256sum "$revision.tar.gz"
```

Record the SHA, archive digest and architecture with the change. Reject a required glibc version above 2.39. Rebuild on the matching Ubuntu image if the ABI is wrong. Never replace the container's libc. The binary embeds the HTML shell, SQLx migrations and the checkout commit used as the asset URL version. Build from a Git checkout so Cargo can read that commit; the existing fresh-checkout release build needs no extra build-time or runtime setting. Ship the entire matching `public/assets` directory alongside it. Node and Cargo are build tools only.

## Approval gate

**Stop before touching the target, secrets, DNS or proxy.** Obtain Cristian's explicit approval for the 7 January window, exact revision and digest, site, database, spend caps and rollback plan. Green CI alone grants no permission. The following steps are for the approved operator. Keep traffic in maintenance mode until the checks pass.

After approval, confirm Ubuntu 24.04, `uname -m`, `getconf GNU_LIBC_VERSION`, a free port 8000 in the site's network namespace, PostgreSQL 16 client tools, executable `/usr/bin/prlimit` from util-linux for PDF checks, a readable CA store and a proxy that can reach the app at that namespace address. Confirm the host firewall keeps port 8000 private. Never expose port 8000 publicly.

## Provision PostgreSQL once

Use the host-managed PostgreSQL 16 cluster. The examples assume port 5432, socket directory `/var/run/postgresql` and a dedicated unprivileged Linux site account named `learnquiz`. Substitute the actual site login consistently. Have the database administrator confirm the socket mount and a matching local peer rule (`local learnquiz learnquiz peer` before broader rules). Keep TCP closed to the public. If peer access is unavailable, have the host provision an approved mapping before proceeding. Never enable trust authentication.

As the cluster administrator, check the version and create a restricted login and its own database. For an existing installation, verify ownership instead of recreating either.

```bash
set -e
export PGHOST=/var/run/postgresql PGPORT=5432
psql -X -d postgres -c 'SHOW server_version' -c 'SHOW unix_socket_directories'
createuser --login --no-superuser --no-createdb --no-createrole learnquiz
createdb --owner=learnquiz learnquiz
```

In a separate shell as the site account, use these connection settings for all database checks and backups. Expect the matching role and database, a true socket check and permission to create tables in `public`.

```bash
export PGHOST=/var/run/postgresql PGPORT=5432 PGUSER=learnquiz PGDATABASE=learnquiz
psql -X -v ON_ERROR_STOP=1 -c "SELECT current_user, current_database(), inet_client_addr() IS NULL AS socket, has_schema_privilege('public','CREATE') AS can_migrate"
```

## Configure one persistent app

Set these in the site's private server process environment. The app reads them at startup. Never put secrets in Vite variables, builds, Git, shell arguments, CI, logs or the web root.

| Variable | Initial setting | Effect |
| --- | --- | --- |
| `BIND_ADDR` | `0.0.0.0:8000` | Listen address. Unset defaults to `127.0.0.1:8000`. Production on Enhance uses `0.0.0.0:8000` because the proxy reaches the site across its network namespace. |
| `DATABASE_URL` | `postgres:///learnquiz?host=/var/run/postgresql&port=5432&user=learnquiz` | Required SQLx socket connection. Enter the literal value in the panel. |
| `GEMINI_API_KEY` | Omit | Only the Rust process may receive the restricted Gemini key through secret injection. With no key, invited users can still log in and reopen saved paths. |
| `GEMINI_USER_DAILY_CENTS` | `0` | Per account. Unset defaults to 150 US cents. |
| `GEMINI_GLOBAL_DAILY_CENTS` | `0` | Across all learners. Unset defaults to 2,000 US cents. |

With `BIND_ADDR=0.0.0.0:8000`, the app relies on the host's network namespace and firewall, not loopback, for isolation. Confirm only the platform proxy can reach port 8000.

Either zero cap blocks new reservations. With a key present, the form still appears for logged-in users and returns 429 at the cap. Use nonnegative whole cents. Each model attempt reserves $0.002 for a topic or $0.007 for a file against both UTC-day limits before sending. Attempts that fail before a billable response release their reservations. A 429 is retried at most once, only when Google supplies `Retry-After` or `retryDelay`; a requested delay over 30 seconds fails fast instead of retrying. Other transient server errors, timeouts and connection failures can retry twice. Successful HTTP responses keep their reservations even when unusable, and interrupted in-flight attempts remain reserved because their provider outcome is unknown. `gemini_model_calls` records operation, attempt, status and outcome for paid model attempts, linked to the estimate and reservation state in `gemini_reservations`, without prompts, answers or documents. These are estimates for this database only. Check [pricing and assumptions](../README.md#gemini-and-spending), configure provider quotas and billing alerts, and monitor actual usage. Alerts alone cannot stop spend.

Use Enhance's persistent application facility or a host-managed supervisor that survives container restarts. There is no `systemctl --user`. Configure one foreground process as the site account with the following settings, substituting the private site path outside the document root.

| Setting | Value |
| --- | --- |
| Working directory | `/home/learnquiz/app/current` |
| Command | `/home/learnquiz/app/current/learnquiz-gemini` |
| Lifecycle | Start after PostgreSQL is available, restart failures with bounded backoff, alert on repeated exits, capture and rotate restricted stdout/stderr |

Keep it stopped during installation. A shell background job will disappear on logout or restart.

## Install and migrate

1. Transfer the archive privately. As the release operator, verify `sha256sum` against the approved digest before unpacking. Set `revision` to the approved full SHA and `archive` to the absolute archive path. Create the private app directory first. Give the site account read and execute access to releases, with write access reserved for the release operator. Retain the previous release, settings and database name.
2. On upgrades, drain traffic, stop the supervised process and take the verified pre-change backup below. Keep writes paused through the cutover. Check migration compatibility with the previous binary.
3. Stage the files and switch the symlink on the same filesystem. Check `ldd` on the verified binary for missing libraries before switching.

```bash
set -eu
cd /home/learnquiz/app
mkdir -p releases
mkdir "releases/$revision"
tar -xzf "$archive" -C "releases/$revision"
ldd "releases/$revision/learnquiz-gemini"
```

```bash
readlink current || true
ln -s "releases/$revision" current.new && mv -Tf current.new current
```

**Start the persistent app.** It reads the Gemini settings, runs pending embedded migrations and serves on `BIND_ADDR` (default `127.0.0.1:8000`). Do not apply the SQL files manually. Check `psql -X -c 'SELECT version, success FROM _sqlx_migrations ORDER BY version'` against the release's [migrations](../migrations). All versions must be present and successful. Stop a restart loop and investigate any mismatch. Never edit migration history to force startup.

## Create the judge account

The live app is invite-only. In a private shell as the site account, set the same `DATABASE_URL` as the persistent app, go to `/home/learnquiz/app/current`, and substitute the organizer-approved judge email:

```sh
./learnquiz-gemini create-user judge@example.org </dev/null
```

The command runs pending migrations and refuses duplicates. If stdin is empty, as with `</dev/null`, it prints a generated password once on success. Share it with the judge through an approved secure channel; never paste it into a ticket or leave it in logs. Use the same command for each other invited account. For a reset, run `./learnquiz-gemini set-password judge@example.org </dev/null`. Both commands also accept a 10–72 byte password piped on stdin from a private source, never as a command argument.

## Serve HTTPS and check the release

Use Enhance's managed certificate and renewal for the approved hostname. Redirect HTTP to HTTPS. Proxy all paths, including `/assets/`, to the same process. On Dragon the platform proxy is outside the site's network namespace, so configure the upstream as the site's namespace address on port 8000 rather than loopback. For an Nginx HTTPS virtual host in the same namespace, the equivalent location is below. Use the panel's supported configuration mechanism and validate before reloading. Disable site and CDN caching. Do not add or override `Cache-Control` at the proxy: the app sends `Cache-Control: no-cache` for every `/assets/` response and changes the asset query string when the release commit changes. Browsers can still revalidate with the file validators. Purge old cached assets on cutover and rollback.

```nginx
location / {
    client_max_body_size 5m;
    proxy_http_version 1.1;
    proxy_request_buffering off;
    proxy_pass http://127.0.0.1:8000;
    proxy_set_header Host $host;
    proxy_set_header X-Forwarded-Proto https;
    proxy_set_header X-Forwarded-For $remote_addr;
    proxy_read_timeout 60s;
    proxy_cache off;
}
```

Allow 5 MiB uploads through each proxy. Disable request body logging and disk buffering for uploads. Preserve cookies, `Set-Cookie`, `X-LearnQuiz`, Inertia headers and the app's private cache directives. Keep requests same-origin. With maintenance bypass for the operator, set `origin` to the approved HTTPS origin without a trailing slash. Check for HTTP 200 on all six requests.

```bash
for base in http://127.0.0.1:8000 "$origin"; do
  for path in /assets/app.js /assets/app.css /; do
    curl -fsS --max-time 10 -o /dev/null -w '%{http_code} %{content_type}\n' "$base$path"
  done
done
```

- Confirm JS and CSS responses include `Cache-Control: no-cache`, the HTML asset URLs include `?v=<release commit>`, content types are correct, the certificate is valid and HTTP redirects. In a fresh browser session verify that only the invitation login is shown and there is no session cookie. Log in with an invited account and verify that a reload keeps the session. Inspect only cookie attributes. Expect `__Host-learnquiz`, Secure, HttpOnly, SameSite=Lax, Path=/, no Domain and a 30-day lifetime. Never weaken Secure for HTTP.
- There is no dedicated health route. A fresh `GET /` renders the login page without writing a learner or session. Use `GET /assets/app.css` for repeated liveness probes and `psql -X -c 'SELECT 1'` separately for database connectivity. Alert on failures.
- Confirm the offline state before enabling spend. Only with approved limits, inject the server key, set both caps and restart. Verify the expected form state without submitting a paid request. Check the supervisor restarts the app with its working directory and environment intact before opening traffic.

## Backup, restore and rollback

Schedule daily dumps through the host scheduler and run one before every upgrade. Use the site account's socket settings above. Mount a private encrypted volume at `/home/learnquiz/backups` outside the release and web roots and grant the backup job access. Record the release SHA, UTC time, digest and learner count with each pre-change dump. Copy completed dumps to encrypted off-host storage, restrict access, monitor failures and rehearse restores regularly. The archive contains personal data and password hashes.

```bash
set -eu
umask 077
backup=$(mktemp -d /home/learnquiz/backups/XXXXXXXX)
pg_dump -Fc -f "$backup/database.dump" "$PGDATABASE"
pg_restore --list "$backup/database.dump" >/dev/null
sha256sum "$backup/database.dump"
```

A readable archive list is only a first check. Before relying on it, verify the recorded digest and restore into a **new, empty** database. Use an isolated environment for drills. For recovery, keep maintenance enabled, stop the app, preserve the current database and obtain approval for any loss of writes after the backup. Have the administrator create the recovery database with the same owner and allow the same peer role for it.

```bash
createdb --owner=learnquiz learnquiz_restore
```

As the site account with the verified `backup` directory selected, run only after successful creation.

```bash
set -eu
pg_restore --exit-on-error --single-transaction --no-owner --no-acl -d learnquiz_restore "$backup/database.dump"
psql -X -d learnquiz_restore -c 'SELECT version, success FROM _sqlx_migrations ORDER BY version' -c 'SELECT count(*) FROM learners'
```

Compare migration versions and counts with the backup point. For a live recovery, invalidate restored sessions before serving users to prevent reviving logged-out tokens. Review account changes and deletions since the dump. Keep previews disabled until the restored spend ledger is reconciled with provider usage or a new UTC day begins.

- **Compatible schema** — stop the app, repeat the symlink switch with the recorded previous SHA, restore its settings, restart and repeat the migration, asset and HTTPS checks. SQLx can reject newer migration versions absent from an old binary. Confirm compatibility on a copy first.
- **Incompatible schema** — keep the failed database intact. Use the verified recovery database with its matching binary and assets, changing the database name in both `DATABASE_URL` and `PGDATABASE`. Check backups now cover the active database. Repeat the checks before restoring traffic. If there is no known-good release, leave maintenance on.

## Troubleshoot without disclosing data

Record only UTC time, release SHA, route without query, status, exit code and sanitized error class. Never share raw logs, environment dumps, database URLs, request bodies, emails, cookies, headers or keys.

| Symptom | Check |
| --- | --- |
| Exits before listening | ABI and libraries, socket path and peer identity, database ownership, migration checksums, integer caps and port conflicts |
| HTML loads without styles or scripts | Supervisor working directory, matching asset pair, proxy path and stale cache |
| Login loops or 401/403 | HTTPS and cookie scope, forwarded cookies and `X-LearnQuiz: 1` on same-origin POSTs |
| 429 | Distinguish auth throttling from preview spend limits. Check UTC day and both caps. |
| 502/503 | Check the configured `BIND_ADDR` and namespace route first. For previews, check key presence without printing it, database availability, provider status, outbound HTTPS and quotas. |

## Rehearsal record · 1 January 2027

- **Verified locally at `4337f5b`** — built assets and the locked x86-64 release on Ubuntu 26.04, checked the highest required symbol (`GLIBC_2.38`), packaged and unpacked the release, then ran it with Ubuntu 24.04's loader and glibc 2.39. PostgreSQL 16.16 used an isolated peer socket. All three migrations passed. Nginx configuration validation, direct and proxied HTTP checks, cookie flags, keyless startup, dump and restore, and a symlink switch between copies of the same release passed.
- **Unverified** — a clean Ubuntu 24.04 build, Dragon/Enhance paths, roles, socket access, supervisor persistence, public DNS and TLS, provider calls and limits, off-host backup automation and rollback across different releases. Recheck these for the approved release. No target access or paid requests were used.
