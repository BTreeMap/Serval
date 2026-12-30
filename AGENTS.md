# AGENTS.md

Serval = self-hosted snippet delivery. Rust server, React/Vite dashboard embedded via `rust-embed`, PostgreSQL 16+ only. One process, two listeners: Control Plane (axum; API and dashboard, `8080`) and Data Plane (own HTTP/1.1 loop; public `GET`/`HEAD` delivery, `3000`). Goal: answer snippet request from memory, never with content older than last edit.

## How to use this file

- Principle = who relies on app, for what, and why they cannot guard it themselves. Ranked by how hard harm is to undo: earlier wins.
- Line under it = what principle already decided here, or fact code cannot show: outside behavior, hazard, measured cost. Line and principle disagree = principle holds, fix line.
- Case without line: ask principle's question, decide. Add line, with its reason, only if next change would decide wrong without it.
- Rule seems wrong for case: say so. Never work around it quietly.
- Fact changed = edit line in place. No history: git keeps it.
- Common principles hold same lines in Lynx, Serval, Eider and Nuthatch down to "Here". Change there = same change in all four.

## Principles

1. Issued link and stored snippet keep working. Link sits in scripts, configs and pages of people nobody can reach. Code can be rewritten any day; link cannot be called back, and overwritten text cannot be brought back. Ask: does every link and row that any earlier release made still work and mean same?
2. Only verified id is served, only verified identity edits; public side holds least it can. Data Plane takes bytes from anyone. Edit changes what every holder of link receives. Ask: who vouches for this, and what does wrong one get or cost?
3. Link answers with snippet as last saved. Cache holds copies, and reader cannot tell copy from truth. Ask: is answer same with cache empty, and with cache filled just before last write?
4. Every claim is checked. Code changes and sentence stays: claim that nothing checks turns false unseen, and next change builds on it. Ask: what would show this false, and did I see it fail?
5. Request does only work its answer needs; no change makes any path slower. Cost is paid on every request, forever. Loss too small to notice is never found later, so only line that holds is none. Ask: what is least this answer needs? Is new path subset of old work, or where is measurement?
6. Nothing without need. Every line, dependency, setting and word is read, kept up and open to attack while it exists; second copy of a fact goes stale. Ask: does problem exist, is this simplest answer, where else is it said?
7. Interface is calm, exact, consistent. Person reads screen in middle of other work, often on phone: each word, movement and difference between apps costs attention, lost input costs work. Ask: does person need this to act now, and what of theirs is lost if it fails?

## 1. Issued link and stored snippet keep working

Live deployments exist.

Nothing is overwritten, nothing deleted: every version stays reachable.
- `content_blocks` write-once: `INSERT ... ON CONFLICT DO NOTHING`. Never `UPDATE`, never `DELETE`.
- `pointer_history` append-only, never pruned, no retention cap. Create writes version 1. `PATCH` or restore that changes text appends one row; same text or metadata (`content_type`, `title`, `description`) alone appends none: client that heard no answer asks again.
- Nothing deletes routes, blocks or history rows.
- Every snippet = editable row in `routes`. No immutable snippet kind. Content id addresses one version; it is not a row in `routes`.
- `PATCH` checks every field first, then saves all in one statement (`Repository::update_route`): refused edit saves nothing.

Schema moves forward only; rows of every earlier release stay valid:
- Schema = `migrations/`, run by `sqlx::migrate!` in `db::connect` at every start, CLI included. Change = new file and check in `tests/upgrade.rs`. Never edit applied file: sqlx compares checksums, refuses to start.
- Change additive. New `NOT NULL` column needs default or backfill. Never drop or rename populated column or table without copy that keeps data.

What issued link is made of = permanent. Change any and every link dies:
- id = base64url without padding of 48 bytes = 32-byte prefix ‖ 16-byte MAC; 64 characters.
- MAC = first 16 bytes of `blake3::keyed_hash(key, prefix)`; key = `blake3::derive_key("serval route-id mac v1", SERVAL_SERVER_SECRET)`.
- Content id prefix = `blake3::hash(content)`; same value is `content_blocks.hash_id`. Depends on content bytes only, never on content type, file name or extension.
- Route id prefix = 32 CSPRNG bytes.
- Placeholder grammar `{{[a-zA-Z0-9_]+}}` = contract with stored templates. Key absent from query stays literal. Repeated query key: last value wins.
- Test for new value: does it leave server and come back after restart or upgrade? Yes = permanent. ETag key (`"serval delivery etag v1"`) and cursor key (`"serval pagination cursor mac v1"`) guard values client can ask for again: changing them breaks no stored data.

Client is someone else's software, value may be pasted from anywhere: honest one is never refused, never cut.
- Input: take all that standard allows, and some drift: longer, padded, other case. Refuse only what no honest client sends, such as NUL, which PostgreSQL text cannot hold: 4xx, never 500, and honest request pays nothing for check. Output: exactly as standard says.
- Length = one `len()` where value is saved, in server only. Bytes: name 256, line 1,024, note 16 KiB, link 64 KiB, text 8 MiB. Page allows a quarter in UTF-16 units (`SIZE` of `noiseless`) and says when text is longer; never `maxLength`, which cuts pasted text unseen. Columns = `text`, no length. What software makes (id, key, token) = its own format, no size here. Whole request = twice largest honest one, at least.

## 2. Only verified id is served, only verified identity edits

Data Plane does no work for id it has not verified:
- Order in `delivery::respond`, never reorder: `RouteId::parse` (length, charset), `signer.verify` (constant time), `If-None-Match` shortcut for content ids, worker's own reference (`cache.near`), shared cache `get_or_load`, ETag compare, render. No cache or database work before verify.
- Failed parse or verify = `404`, same as unknown id. Malformed id on Control Plane = `400`.
- Cache holds hits only. Unknown id = `Err` from loader, so nothing negative is cached.

Public side reads, never writes, and never guesses:
- Data Plane: `GET` and `HEAD` on `/{id}` and `/{id}/{filename}` only. No authentication, no telemetry, no analytics state.
- Own HTTP/1.1 loop (`delivery/http.rs`); `httparse` parses, nothing else does. No request bodies: `Transfer-Encoding`, or `Content-Length` other than `0`, = `400` and close, so no proxy in front can disagree about where request ends. Other method = `405` and close. Head over 16 KiB or over 64 headers = `431` and close. No HTTP/2.
- Slow client cannot hold worker: 30 s to send one head, 120 s idle between requests, 30 s for blocked write.
- Data Plane pool pinned to `default_transaction_read_only = on` (`db::connect_read_only`). Migrations never run through it.
- Every Data Plane response, errors included (`http::head` writes them): `X-Content-Type-Options: nosniff`, `Content-Security-Policy: default-src 'none'; sandbox`, `Referrer-Policy: no-referrer`. Query values land in body unescaped; these headers keep any content type inert. Do not rewrite content types instead.
- File name extension picks response MIME (`mime_guess`), else stored `content_type`. Never affects id.

Identity comes from verifier alone, and only verifier builds its type:
- `Caller` (`auth/mod.rs`, extracted in `api/extract.rs`) = only source of identity in handlers: validates token, asks no database. Identity = `sub` alone. Users are not stored; table `admins` names admins, only CLI writes it. Admin never comes from token claim. `email` claim goes from token to `/api/me` for display: no query, no log, never stored. `AUTH_MODE=none`: user `local-dev`, always admin.
- `oauth`: Bearer JWT. `cloudflare`: `Cf-Access-Jwt-Assertion`. Both: one `TokenValidator` (`auth/token.rs`), RSA keys only: signature, `iss`, `aud`, `exp`, `sub`, all required, since `jsonwebtoken` alone lets missing claim pass.
- Key set: renewed in background, old keys stay if that fails, unknown key id = at most one fetch in 30 s, in task that client cannot cancel. Provider outage never stops start, never makes known key wait: provider's trouble must not lock out who holds good token.
- `RouteId`, `ContentHash` validate in `parse` at boundary; `PageLimit::of` brings any limit into 1..=50. `from_signed` only for signer output. `Repository` holds no key: caller computes ids with `IdSigner`.

Every read and write says who may:
- Route read or write needs owner or admin (`authorize`): owner first, so `admins` is read only for someone else's snippet and `/api/me`. List, search: `RouteFilter::visible_to` says what caller may see (`None`: admin), `owner_id` and `q` only narrow it. Same rule in Lynx.
- Version preview and restore accept hash only when it is in that route's ledger. No path reads arbitrary blocks.
- Cursor = `base64url(json ‖ 16-byte MAC)`, tagged by kind (`snippets_v1`, `history_v1`). Position, not capability: query still runs under caller's ownership check. Keyset only, never `OFFSET`. History cursor carries `snapshot_total` and `loaded_count` so `version_number` stays stable while ledger grows.

Nothing leaks, and nothing outside gets more than it needs:
- Never log `DATABASE_URL` or `SERVAL_SERVER_SECRET`. `log_startup_config` logs every other setting. `ApiError::Internal` logs cause, returns opaque body.
- Control Plane sends no CORS headers. Dashboard is same origin; `npm run dev` proxies `/api`. Cross-origin browser caller = design its authentication first, then CORS.
- Dashboard: no client-side tracking, never calls Data Plane.
- Workflows: top-level `permissions: {}`, jobs read only (`sync-skills.yml` writes). Publishing rights: BTreeMap/actions, in jobs that run no code from here.

## 3. Link answers with snippet as last saved

- Freshness = invalidation only. Every Control Plane write that changes what an id serves awaits `cache.invalidate(&id)` before it responds: create, `PATCH`, restore. No TTL, no staleness window, no background refresh.
- `PATCH`, restore: evict after an error too, edit may be saved; run save and eviction inside `api::finish`, because Axum drops handler when client leaves.
- Last edit = last one to get row's lock: `next_version!` (`db/repo.rs`) compares and dates under that lock. `now()` alone = when transaction began: links would serve one text while list of versions names other as newest.
- Load that began before a write must not outlive it. `invalidate` advances id's write epoch, then evicts. Entry carries epoch at which its load began; `near` and `get_or_load` reject entry older than writes caller must observe. Entries enter moka and worker's slots (`keep`) only through `get_or_load`.
- Every read of an entry checks epoch. No path may hand out entry on identity of id alone.
- Both planes share one `DeliveryCache` handle in one process (`main.rs`). Split planes or run replicas = stale reads. Cross-process invalidation is out of scope.
- Copies outside server: live route sends `Cache-Control: no-cache`, ETag = keyed BLAKE3 over all that answer depends on: `target_hash ‖ content_type`, then that tag `‖ raw query` when text has a placeholder. Content id never changes, so `public, max-age=31536000, immutable`, ETag = `"<id>"`. Every `200` carries strong ETag.

## 4. Every claim is checked

- Strongest check that fits: type (runs every build), test (every push), proof or model where app has one, measurement (dated, with its conditions). Sentence in docs = weakest: nothing runs it.
- Type: wrong state cannot be written. Exclusive states = enum or `readonly` discriminated union, matched exhaustively. Outside value = parsed once at boundary, into type that only parser builds. Checker complains (borrow checker, `react-hooks`, `typescript-eslint`) = shape is wrong: change shape, never `.clone()`, `Arc`, `Box<dyn _>` or `eslint-disable` to quiet it.
- Failure = value (`Result`, `?`), never swallowed. Setting that does not parse stops start: default would claim that setting is in force.
- Changed behavior = test in same change, at lowest layer that has it. New assertion: put defect in, see it fail, then keep.
- Test waits for event, never for time. To show that something does not happen, first wait for moment it would. Flake = defect, in test or app: find cause, never retry or sleep longer.
- Docs and comments say what is true now: no "was", "previously", "no longer", no decision dates. They claim nothing beyond what ran or was proved. What script can compare with code, script compares.
- Done = every command under Commands passes.

Here:
- Rust errors: `thiserror` types, `anyhow` at boundary.
- `docs/operations.md` names every setting and its default: unit test of `src/config.rs` sets each to its default, and to nothing, and expects no difference.
- Whoever made a change is no witness of it. `e2e/`: browsers use released binary, and judge (`e2e/judge.mjs`) hears every request, holds each answer against docs, asks server itself after each change, reads texts on public port, and does all that again after restart. Rule in docs changes = rule in judge changes, from docs, never from code.
- Flows run in Chromium and Firefox as on a computer, and in WebKit as on an iPhone (`ENGINE=`). They differ in what nobody writes down: what is still stored when page goes, what is asked again by itself, what can be typed. Rule of page holds in all three. Test that has to tell them apart says why.
- Defect that a person can meet = flow in `e2e/`. Random use (`e2e/random.test.mjs`) finds what no flow thought of: it prints its seed, `SEED=` repeats its choices.
- Wire behavior of Data Plane (framing, refusals, keep-alive, shutdown): `src/delivery/tests.rs`, real sockets, filled cache, no database.
- Behavior of API needs test in `tests/acceptance.rs`: real PostgreSQL, both planes over HTTP. `#[sqlx::test]` gives each test a migrated database of its own (`DATABASE_URL` user must be allowed to create databases). CI runs oldest supported major.
- Must stay green whatever else changes: `cross_thread_invalidation`, `tolerant_rendering`, `content_addressed_delivery`, `infinite_ledger` (100 edits = 101 rows), `forged_ids_are_rejected_by_the_data_plane`.
- Performance harness (`tests/performance_harness.rs`, ignored tests): peak load, then forged-id flood with concurrent writes. CI runs it on `x86_64-unknown-linux-musl`, the build the image ships. Thresholds = `PERF_*` variables; canonical set in `performance.yml`. Report: `target/performance-harness-report.json`.
- Flamegraphs: feature `profiling`, Cargo profile `profiling`; settings `PERF_FLAMEGRAPH_*` in `tests/performance_harness/profiling.rs`; output `target/flamegraphs/peak.svg`, `adversarial.svg`. Built on glibc target: pprof on static musl unwinds almost no frames.
- `tests/README.md` describes harnesses.
- `.github/smoke-test.sh` = image as compose file runs it: read-only root, no capabilities, create through Control Plane, fetch from Data Plane. CI runs it on both platforms, in pull requests and on image it publishes.
- `frontend/src/lib/` = pure core: imports nothing outside itself (npm fine), `.ts` extensions, runs unbundled under `node --test`. `draft.ts` (what composer holds, what edit sends), `kinds.ts`, `errors.ts`, `format.ts`.
- Frontend tests run through `frontend/scripts/run-suite.mjs`, which fails on empty suite. `src/lib/*.test.ts` cover pure core; `src/icons.test.ts` and `src/public-assets.test.ts` check files under `public/`, which no build step parses. Helper file name must not match Node test discovery (`*.test.*`, `test-*`, `test/`).
- `npm run verify` = lint, test, build: what CI runs. `Dockerfile` only builds.

## 5. Request does only needed work

- Bound first: name least work answer needs (its system calls, its one query, O of what changed), keep path there. Judge against that floor, not last release: creep hides in small steps.
- "No slower" = by construction (new path does subset of old system calls, database round trips, allocations, locks, shared writes) or by measurement: both builds, one machine, ABBA order, server CPU per request. Requests per second depend on client and neighbors. Commit body says which.
- What depends on stored value alone = computed once, at write or load.
- Allocator = Microsoft's `mimalloc` crate on every target: musl's malloc takes one lock for all threads. Default features: `secure` slows it to catch heap bugs that safe Rust already prevents. New version = benchmark before merge.

Here:
- Floor = bare `epoll` loop that answers each read with same bytes (one `recv`, one `writev`, no other work). `cargo bench` runs it beside Data Plane for every scenario: worker CPU per request, best of interleaved rounds. Judge change by `over` and `ratio` columns. Kernel column = TCP stack, and on loopback over half of it is delivering response to client's socket. Reference, musl on shared 2.3 GHz Xeon, ratio to floor: forged id, `304`, 20 KiB static 1.05 to 1.3; 20 KiB with 8 placeholders 1.5.
- Cached snippet without placeholder to fill: one `recv`, one `writev`, no heap allocation, no write to memory another core reads. Body goes out as slice of cached content, never copied.
- Hit is answered from worker's own slots (`DeliveryCache::near`), inside one synchronous call that ends in `try_write_vectored`. No reference count, no moka access log. Every 64th hit of a slot goes through moka so it still sees use. All threads' slots together hold at most 1/8 of byte budget.
- Done at load, not per request: placeholder positions (`Template::compile`, one forward pass, worst case O(N)), ETag of unrendered content.
- Request with Q query bytes, K distinct keys, P placeholders costs O(Q log K + P): no scan, no copy of literal text. Query pair without `%` or `+` is borrowed, not decoded. Body length comes from keys (`Template::rendered_len`), not from walking pieces. Body = slices of content and of values; pieces beyond `MAX_PIECES` are joined. Slices beat one joined buffer: measured.
- Memory of one response does not grow with its length. Pieces that fit in `MAX_JOINED` are joined and go out in one write; longer body goes out in `STEP` writes (`Reply::send_rest`), worker yields between them. Never build rendered body whole: 10 KB template times 15 KB value = 30 MB, 1 MB template = 3 GB.
- `MAX_JOINED` and `STEP` are measured under BBR. Up to 1 MiB, small steps cost more CPU: each write wakes reader. Longer single write outgrows BBR window and waits for ACKs, which kernel handles only every 16 segments (about 1 MiB) while write runs; step ends write, so ACKs are handled. Keep `STEP` below 65,160 bytes, largest segment at MTU 1500: 64 KiB spills into second segment, up to twice the CPU. CUBIC and Reno keep larger window, so steps gain less there. Change either size = measure 200 KB to 30 MB under BBR and CUBIC, over loopback and Docker bridge, several value lengths, second copy of old binary as noise reference.
- Short copies and compares of known length go through arrays (`RouteId::as_bytes`, `Tag`, fixed text in `http::head`), so compiler does them in place. musl `memcpy`/`memcmp` are slow for short runs: call plus byte loop. Profile shows them = new short copy of unknown length crept in.
- One worker thread per listener, each a single-threaded runtime (`spawn_workers`); connection stays on core that accepted it. Data Plane binds one `SO_REUSEPORT` socket per CPU. Workers do no database I/O: on miss, worker runs `get_or_load`, and only fetch and `CachedSnippet::new` run on `DeliveryState::loader` runtime.
- Read with `stream.read`, not `readable` plus `try_read`: second form costs extra `recv` per request.
- Per connection, made once: one timer (re-armed when it fires early) and one `stop.changed()` future. Neither is rebuilt per request; new `changed` takes lock shared by all workers.
- Query = one round trip: pool tests connection only after a second of idleness (`db::open`). `requests_ask_the_database_no_more_than_they_must` counts them for each request: more = decide, then change number there.
- Miss = 1 round trip, one statement (`Repository::fetch_for_delivery`): `UNION ALL` of primary-key probe on `routes` and on `content_blocks`. At most one row. Concurrent misses for one id share one load.
- One moka lookup per request. moka counts every lookup, hit or miss, toward key's frequency; second lookup per miss makes cold keys look popular and raises miss rate under budget pressure.
- Cache bounded by bytes (`CACHE_BYTE_BUDGET`, moka weigher), never by entry count. `OVERHEAD` = measured cost of an entry besides its text: field added there = measure again.
- `routes.updated_at` = `changed_at` of newest ledger row; statement that appends row sets it. Lists sort by it: page of owner or of everyone = one index scan. Search has no index on purpose: index would slow every create, scan of titles is cheap. Never search text: 20,000 snippets of 10 KB took over 1 s.
- mimalloc set in `lib.rs`, so tests and benches measure what ships. Measured: musl's allocator cuts throughput by more than half.

## 6. Nothing without need

- First check that problem exists, then simplest design. Prefer deleting to adding. One implementation per concern. Abstraction only for second real use. Files small, single-purpose.
- One fact, one place. So no `.env.example`. Copies that cannot be avoided are named under "Here" and change together.
- One maintainer, four apps: same problem = same solution, same name, same words; difference needs reason. Same outright: UI kit (npm package `noiseless`: change it in BTreeMap/ui, then raise it here), `frontend/icon/icons.sh`, names in `docs/`, shape of `docker-compose.yml` and `.env`, input sizes.
- Linux only: no code, CI job or binary for another system.
- Image = `scratch` and one static musl binary; runs as plain user, read-only, without capabilities. New runtime file only if binary cannot run without it. arm64 binary is non-PIE (Rust aarch64 musl has no static-pie): accepted.
- Dependencies latest stable, none unused, no unused feature, test-only crate under `[dev-dependencies]`. Official actions pinned to `v{major}`.
- Config = environment variables only. New or changed one: code that reads it and table in `docs/operations.md` together. Into README only if every deployment needs it.
- Comment = reason code cannot show: outside behavior, order, hazard, stored format, unit, measured cost. Try better name first. Caveman, one line, about ten words. Never restates name, type or next line. No banners. Doc comment same, unless tool prints it (clap help).

Here:
- Image holds `/serval` and CA bundle, one layer, uid 65532. No glibc: it puts far more C in process than musl.
- `Dockerfile` = only build recipe. Released binaries are taken out of image.
- Settings in `config.rs`, read through `Settings` (`settings.rs`), one method per kind; empty = unset.
- File that Lynx, Serval and Eider share says so in its first line: change it in all three.
- Copies that change together: Rust version in `rust-toolchain.toml`, `Cargo.toml` `rust-version`, `Dockerfile`; Node version in `Dockerfile` and in `verify-npm-project` of BTreeMap/actions; `icon/mark.svg` (only icon source), same shapes in `src/emblem.tsx`, icons and manifest in `public/` from `icon/icons.sh` (rsvg-convert, ImageMagick, run by hand; tests compare); placeholder grammar (`src/renderer.rs`) and `MAX_HEAD` (`src/delivery/http.rs`) in `lib/template-cost.ts`, where `lib/placeholder-cases.json` tests grammar on both sides: grammar case goes there.
- `cargo machete` finds unused crates by name only; `cargo tree -e features -i <crate>` shows which feature pulls a crate. `typescript` stays `~6.0` while `typescript-eslint` rejects 7. `pprof` = dev-dependency; release binary never links it.
- One way each: every dashboard request goes through `api.ts`, no `fetch` elsewhere; delivery link = `deliveryUrl(id)`: `data_plane_url` from `GET /api/auth-info`, else build-time `VITE_DATA_PLANE_URL`, else port `3000` on dashboard host. No hardcoded origin.

## 7. Interface is calm, exact, consistent

Who reads what:
- README = for users and operators, plain short prose: one sentence that defines app, pictures, first start, features, then what cannot be undone and limits. No implementation detail.
- `docs/` = for experienced operator or engineer, register of systems paper: exact terms, each mechanism with its cost and consequence, each number with its conditions. Sections, in this order where app has subject: Deployment model, Authentication, Authorization, Storage, Backup and recovery, Upgrades, Limits, Configuration.
- Names in `docs/`: lower case, hyphens, noun for subject, then variant. `operations.md`, `api.md`, `performance.md` (design for speed), `measurement.md` (method), `benchmarks/<date>-<subject>.md` (one record), `screens-light.webp`, `screens-dark.webp`. Title = app, then subject. New purpose = one new noun of same kind, in all four.
- README pictures = two phone screens (390x660 at 2x) side by side, rounded, transparent around, WebP quality 80. Example data only; names from outside services in their real shape. Shown screen changes = both pictures change, same PR.
- Setup = `docker-compose.yml` and `.env`. Compose file needs no edit for a setting: sets `DATABASE_URL`, stops with reason when required variable is missing, passes all of `.env`. README shows one finished `.env`; comment stands on line above value, never beside: `docker run --env-file` takes that for value.

Words:
- Text on screen, in CLI, log and error = least that works. Three jobs only: name a thing, say what a choice costs before it is made, say how to recover from failure. None of them, or screen already says it = delete.
- Standard term, one name per thing. No hype, no homely word ("bound to its hostname", not "belongs to it forever"). Heading, label = noun. Button = verb. Labels of one set = one shape. Placeholder = name of value. Server "responds" and "returns"; who runs it = "server administrator". No dash, no "(s)", no "optional".
- Full sentence only for note, question, log line, server's error. Error on screen = cause alone, one line on phone (design guide of `noiseless`, "Failing"), so server's message is written for user.

Behavior:
- Screen work: read `frontend/node_modules/noiseless/docs/design.md` first: look, waiting, failing. New class in app's own CSS only when `noiseless` has none. No Tailwind, no web font, no second icon set.
- What page waits for = `Source`, shown by `useAnswer`. No loading flag, no fetch in component.
- Nothing typed is lost; nothing on screen moves for passing state. Ask before what cannot be taken back, never before what undoes another action. Light and dark follow device.

Here:
- Say `link`, not delivery URL. Number on screen has its condition.
- Sources in `frontend/src/sources.ts`. Snippet page: head at once from pressed row (router `state`), then details and text together (one source), text in `Unroll`. First page's sources (`sourcesOf`) are read before first render, beside sign-in check: new page = add it there.
- Change goes through `changing` (`sources.ts`): when no answer says what became of it, page reads again. Sign-in ended = words alone ("Reload to sign in"), page stays: what is typed is still there.
- New page starts at top (`usePlace`), same page with other filters stays. Back and Forward keep place: needs list on screen in same frame, so remembered list. Back arrow = browser's Back when its page was just before.
- Search and user live in address (`lib/filters.ts`), so Back, reload and bookmark keep them. Router state (`SnippetState`) takes that address to snippet page for its back arrow, and through edit. Admin starts with everyone's snippets and narrows by `Whose` beside heading, same as in Lynx.
- Cursor is black box: store, send back, never parse. After create, update or restore: `answers.changed("snippets")`, first page of every list is read again and `pages.renew` keeps pages after it. `version_number` comes from server, never from array position.
- Icon = kind of snippet, from content type, else extension in title, else plain text (`lib/kinds.ts`). Nothing stored for it. Tone = which snippet, from its id.
- Version row leads with `target_hash` (`Slip`): it says which text. Mark = `Patches` from `target_hash`: same text, same mark. Number says only order, so it stands below, with editor when someone else.
- Restore shows only where text differs from live one (`history[0]`), so row without it = what snippet serves now. No label for it: newest stands first.
- `Composer` = one form for new snippet and edit. Edit asks for itself and starts from fresh answer (`useStart`): page may have stood there for an hour. It sends changed fields only (`changesFrom`): rest is as someone else saved it meanwhile.
- User shows as email from `/api/me` for self, first 8 characters of id for others. Full id always copyable (`UserId`, menus).
- Only `ApiError` message reaches user (`messageOf`).
- Repeated placeholder (64 times or more) gets advice under composer, not validation: submit unchanged, server accepts any template. Advice = `Note kind="warn"`, role `note`: it changes while user types, so screen reader finds it through `aria-describedby` and is not interrupted. `template-cost.ts` scans on every edit: time change in real browsers, not Node. Chromium copies string to bytes slower than whole scan takes.

## Commands

```bash
cargo fmt --all -- --check
cargo clippy --all-features --all-targets -- -D warnings
DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres SERVAL_SERVER_SECRET=$(openssl rand -hex 32) cargo run
cargo test                                                                 # unit
export DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres   # for tests below
cargo test --all-features                                                  # unit and acceptance
docker build -t serval:dev . && .github/smoke-test.sh serval:dev           # image as shipped
cargo bench                                                                # Data Plane CPU per request
cargo test --release --features integration --test performance_harness -- --ignored --nocapture
RUSTFLAGS="-C force-frame-pointers=yes" cargo test --profile profiling --features integration,profiling \
  --test performance_harness representative_hot_path_flamegraphs -- --ignored --nocapture
cd frontend && npm ci && npm run verify                                    # lint, test, build
cargo build --release && (cd e2e && npm ci) && node --test 'e2e/*.test.mjs'  # people with browsers
```

`build.rs` runs `npm ci` (when `node_modules` missing) and `npm run build`, then cargo embeds `frontend/dist`. `SERVAL_SKIP_FRONTEND_BUILD=1` skips it; missing `dist` gets placeholder page. `npm run dev` proxies `/api` to `localhost:8080`.

## Layout

| Path | Concern |
|---|---|
| `src/main.rs` | CLI (`serve`, `admin`), wiring of both planes, listeners |
| `src/config.rs`, `src/settings.rs` | Every setting; how settings are read |
| `src/crypto.rs` | `IdSigner`: ids, MAC, ETag, cursor MAC |
| `migrations/` | Database schema |
| `src/db/` | Pools, migrations at start, models, `Repository` queries |
| `src/cache.rs` | `DeliveryCache` |
| `src/delivery/` | Data Plane: accept loop, workers, request handling; `http.rs` = wire format |
| `src/renderer.rs` | `Template`: placeholder compile, resolve, output piece by piece |
| `src/api/` | Control Plane: routes, handlers, cursors, embedded dashboard |
| `src/auth/` | `Caller`, auth modes, token validation, key set |
| `e2e/` | End-to-end tests: `world.mjs` (server, proxy, provider, browsers), `judge.mjs`, `app.mjs` (what a person does on page), flows |
| `tests/`, `benches/` | Acceptance suite, upgrade from an older database, performance harness, CPU-per-request benchmark |
| `frontend/src/lib/` | Pure core |
| `frontend/icon/` | Icon source `mark.svg`; `icons.sh` makes `public/` from it |
| `frontend/src/` | API client, sign-in, screens |
| `.github/skills` | Submodule of [BTreeMap/SKILLs](https://github.com/BTreeMap/SKILLs), read-only here; `.claude/skills` links to it; `sync-skills.yml` advances it |

## CI and releases

- Checks = `.github/workflows/checks.yml`, read rights only. Publishing waits for whole file: new check = job there, nowhere else.
- `ci.yml`, `update-container-image-tags.yml` = same in every project. Jobs that write come only from [BTreeMap/actions](https://github.com/BTreeMap/actions); its AGENTS.md has rules for rights and caches.
- Merge to `main` = version `x.y.z-date-commit`, published as pre-release once checks pass. x.y.z = `version` in `Cargo.toml`: change it, then `cargo check` for `Cargo.lock`. Never create release or Git tag by hand.
- Release = pre-release box cleared on Releases page. Image tags follow.
- Faster check still fails for every reason it failed before. Skipped, cached or narrowed so that it cannot = not a check.

## Commits

Conventional Commits. Imperative, capitalized subject, 70 characters max. Body wrapped at 72, says why. Small commits, each one builds. End every commit with:

```text
Co-authored-by: Joe Fang <25814618+MinecraftFuns@users.noreply.github.com>
Co-Authored-By: Claude <noreply@anthropic.com>
```

No tool, session or tracking links in commit messages.

Details: [git-commit](.github/skills/git-commit/SKILL.md) skill (`git submodule update --init`).
