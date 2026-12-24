# AGENTS.md

Serval = self-hosted snippet delivery. Rust server, React/Vite dashboard embedded via `rust-embed`, PostgreSQL 16+ only. One process, two listeners: Control Plane (axum; API and dashboard, `8080`) and Data Plane (own HTTP/1.1 loop; public `GET`/`HEAD` delivery, `3000`). Goal: answer snippet request from memory, never with content older than last edit.

## Writing

- README = front page for users and operators, short humanized prose: one sentence that defines app, pictures, first start, features, then what user cannot undo and limits. No implementation detail. This file: what next code change needs, caveman.
- `docs/` = for experienced operator or engineer, register of systems paper: exact terms, each mechanism with its cost and consequence, each number with its conditions, sentences that connect cause and effect. No hype, no history. Same section names in all four apps, in this order, where app has subject: Deployment model, Authentication, Authorization, Storage, Backup and recovery, Upgrades, Limits, Configuration.
- File names in `docs/` = one vocabulary for Lynx, Serval, Eider and Nuthatch. Lower case, hyphens, noun for subject, then variant: `operations.md` (deploy, access, recovery, configuration), `api.md` (endpoints), `performance.md` (design for speed), `measurement.md` (method), `benchmarks/<date>-<subject>.md` (one record), `screens-light.webp`, `screens-dark.webp` (README pictures). Title = app, then subject. New purpose = one new noun of same kind, added here in all four. Capitals only for names that tools look for: `README.md`, `AGENTS.md`, `LICENSE`.
- README pictures = two phone screens (390x660 at 2x) side by side, rounded, transparent around, WebP quality 80. Example data only, and names from outside services in their real shape. Shown screen changes = both pictures change, same PR.
- Text on screen, in CLI, log and errors = least that works. Three jobs only: name a thing, say what a choice costs before it is made, say how to recover from failure. None of them, or screen already says it = delete. Standard term; no hype, no homely words ("bound to its hostname", not "belongs to it forever"). Heading, label = noun. Button = verb. Labels of one set = one shape. Full sentence only for note, question, log line, server's error. Error on screen = cause alone, phrase of 24 characters: one line on phone. No status code, no exception name. Place says what failed, button says what to do next. One name per thing. Placeholder = name of value, never question or advice. Server "responds" and "returns"; whoever runs it = "server administrator". No dash, no "(s)", no "optional".
- Comment = reason code cannot show: outside behavior, order, hazard, stored format, unit, measured cost. Every reader pays for it, and it goes stale unseen: try better name first. Caveman, one line, about ten words. Never restates name, type or next line. No banners. Same for doc comments, unless tool prints them (clap help).
- Docs and comments state current truth only. No history: no "was", "previously", "no longer", no decision dates, no story of how code got here. Git keeps history.
- Line stays only while next change needs it. Settled or stale = delete. Change = edit line in place, never append correction.
- Setup = `docker-compose.yml` and `.env`, same shape in Lynx, Serval, Eider and Nuthatch. Compose file needs no edit for a setting: it sets `DATABASE_URL`, stops with a reason when required variable is missing, passes all of `.env`. README shows one finished `.env`: secret, address, sign-in, each group with one line of comment above, never beside: `docker run --env-file` takes that for value. No `.env.example`: second copy goes stale.
- New or changed environment variable: update `src/config.rs` and table in `docs/operations.md` together. Into README only if every deployment needs it.

## Principles

Ranked; earlier wins on conflict.

1. Stored data never breaks.
2. Data Plane serves only verified ids, never stale content.
3. Public plane holds least privilege.
4. Authority lives in types.
5. Hot path stays at its bound.
6. Claims that matter are tested.
7. Least code, least runtime.

## 1. Stored data never breaks

- Live deployments exist. Code may be rewritten freely; stored rows and issued URLs must keep working.
- Schema = `migrations/`, run by `sqlx::migrate!` in `db::connect` at every start, CLI included. Schema change = new file and a check in `tests/upgrade.rs`. Never edit applied file: sqlx compares checksums, refuses to start.
- Schema change additive. New `NOT NULL` column needs default or backfill. Never drop or rename populated column or table without copy that keeps data.
- `content_blocks` write-once: `INSERT ... ON CONFLICT DO NOTHING`. Never `UPDATE`, never `DELETE`.
- `pointer_history` append-only, never pruned, no retention cap. Create writes version 1. Each content `PATCH` and each restore appends one row, also when content is identical to current. Metadata change (`content_type`, `title`, `description`) appends no row.
- `routes.updated_at` = `changed_at` of newest ledger row. Statement that appends row sets it. Lists sort by it: page of owner or of everyone = one index scan. Search has no index on purpose: index would slow every create, scan of titles is cheap. Never search text: 20,000 snippets of 10 KB took over 1 s.
- `PATCH` checks every field first, then saves all in one statement (`Repository::update_route`): refused edit saves nothing.
- Nothing deletes routes, blocks or history rows.
- Every snippet = editable row in `routes`. No immutable snippet kind. Content id addresses one version; it is not a row in `routes`.
- Persistent formats, change any and every issued URL dies:
  - id = base64url without padding of 48 bytes = 32-byte prefix ‖ 16-byte MAC; 64 characters.
  - MAC = first 16 bytes of `blake3::keyed_hash(key, prefix)`; key = `blake3::derive_key("serval route-id mac v1", SERVAL_SERVER_SECRET)`.
  - Content id prefix = `blake3::hash(content)`; same value is `content_blocks.hash_id`. Depends on content bytes only, never on content type, file name or extension.
  - Route id prefix = 32 CSPRNG bytes.
- Placeholder grammar `{{[a-zA-Z0-9_]+}}` is contract with stored templates. Key absent from query stays literal. Repeated query key: last value wins.
- ETag key (`"serval delivery etag v1"`) and cursor key (`"serval pagination cursor mac v1"`) protect transient values; changing them breaks no stored data.
- Input: take all that standard allows, and some drift: longer, padded, other case. Refuse only what no honest client sends, such as NUL, which PostgreSQL text cannot hold: 4xx, never 500, and honest requests pay nothing for check. Output: exactly as standard says.
- Length = one `len()` when value is saved, in server only. Bytes: name 256, line 1,024, note 16 KiB, link 64 KiB, text 8 MiB. Page allows a quarter in UTF-16 units (`kit/sizes.ts`) and says when text is longer, never `maxLength`: it cuts pasted text unseen. Columns = `text`, no length. What software makes (id, key, token) = its own format, no size here. Whole request = twice largest honest one, at least.

## 2. Data Plane serves only verified ids, never stale content

- Order in `delivery::respond`, never reorder: `RouteId::parse` (length, charset), `signer.verify` (constant time), `If-None-Match` shortcut for content ids, worker's own reference (`cache.near`), shared cache `get_or_load`, ETag compare, render. Failed parse or verify = `404`, same as unknown id. No cache or database work before verify.
- Freshness = invalidation only. Every Control Plane write that changes what an id serves awaits `cache.invalidate(&id)` before it responds: create, `PATCH`, restore. No TTL, no staleness window, no background refresh. `PATCH`, restore: evict after an error too, edit may be saved; run save and eviction inside `api::finish`, because Axum drops handler when client leaves.
- Both planes share one `DeliveryCache` handle in one process (`main.rs`). Split planes or run replicas = stale reads. Cross-process invalidation is out of scope.
- Load that began before a write must not outlive it. `invalidate` advances id's write epoch, then evicts. Entry carries epoch at which its load began; `near` and `get_or_load` reject entry older than writes caller must observe. Entries enter moka and a worker's slots (`keep`) only through `get_or_load`.
- Every read of an entry checks epoch. No path may hand out entry on identity of id alone.
- Cache holds hits only. Unknown id = `Err` from loader, so nothing negative is cached. Concurrent misses for one id share one load.
- One moka lookup per request. moka counts every lookup, hit or miss, toward key's frequency; second lookup per miss makes cold keys look popular and raises miss rate under budget pressure.
- Miss = one statement (`Repository::fetch_for_delivery`): `UNION ALL` of primary-key probe on `routes` and on `content_blocks`. At most one row.
- Live route: `Cache-Control: no-cache`, ETag = keyed BLAKE3 over `target_hash ‖ raw query` when query fills a placeholder, else over `target_hash` alone (computed once, at load: same body, same tag). Content id: `public, max-age=31536000, immutable`, ETag = `"<id>"`. Every `200` carries strong ETag.
- Cache bounded by bytes (`CACHE_BYTE_BUDGET`, moka weigher), never by entry count.

## 3. Public plane holds least privilege

- Data Plane: `GET` and `HEAD` on `/{id}` and `/{id}/{filename}` only. No authentication, no telemetry, no analytics state.
- Data Plane speaks HTTP/1.1 through its own loop (`delivery/http.rs`); `httparse` parses, nothing else does. No request bodies: `Transfer-Encoding`, or `Content-Length` other than `0`, = `400` and close, so no proxy in front can disagree about where request ends. Other method = `405` and close. Head over 16 KiB or over 64 headers = `431` and close. No HTTP/2.
- Slow clients cannot hold a worker: 30 s to send one head, 120 s idle between requests, 30 s for a blocked write.
- Data Plane pool pinned to `default_transaction_read_only = on` (`db::connect_read_only`). Migrations never run through it.
- Every Data Plane response, errors included (`http::head` writes them): `X-Content-Type-Options: nosniff`, `Content-Security-Policy: default-src 'none'; sandbox`, `Referrer-Policy: no-referrer`. Query values land in body unescaped; these headers keep any content type inert. Do not rewrite content types instead.
- File name extension picks response MIME (`mime_guess`), else stored `content_type`. Never affects id.
- Never log `DATABASE_URL` or `SERVAL_SERVER_SECRET`. `log_startup_config` logs every other setting.
- Control Plane sends no CORS headers. Dashboard is same origin; `npm run dev` proxies `/api`. Cross-origin browser caller = design its authentication first, then CORS.
- Workflows: top-level `permissions: {}`; job that runs dependency code (`npm ci`, cargo build) gets read-only token; job with write token runs no build code. `docker-publish.yml` never runs on pull requests. Caches saved only by trusted runs: rust-cache by pushes to `main`, Docker layer cache by `docker-publish.yml` (`main`, release tags).

## 4. Authority lives in types

- `Caller` extractor (`api/extract.rs`) = only source of identity in handlers: validates token, asks no database. Identity = `sub` alone. Users are not stored; table `admins` names admins, only CLI writes it. `email` claim goes from token to `/api/me` for display: no query, no log, never stored. Admin never comes from token claim. `AUTH_MODE=none`: user `local-dev`, always admin.
- Route read or write needs owner or admin (`authorize`): owner first, so `admins` is read only for someone else's snippet and `/api/me`. List, search: `RouteFilter::visible_to` says what caller may see (`None`: admin), `owner_id` and `q` only narrow it. Same rule in Lynx.
- Version preview and restore accept hash only when it is in that route's ledger. No path reads arbitrary blocks.
- `RouteId`, `ContentHash` validate in `parse` at boundary; `PageLimit::of` brings any limit into 1..=50. `from_signed` only for signer output.
- Malformed id: Control Plane `400`, Data Plane `404`.
- Cursor = `base64url(json ‖ 16-byte MAC)`, tagged by kind (`snippets_v1`, `history_v1`). Position, not capability: query still runs under caller's ownership check. Keyset only, never `OFFSET`. History cursor carries `snapshot_total` and `loaded_count` so `version_number` stays stable while ledger grows.
- `Repository` holds no key: caller computes ids with `IdSigner`.
- Tokens: `kid` required; signature, `iss`, `aud`, `exp` checked, all required, since `jsonwebtoken` alone lets missing claim pass. Key set renewed in background, old keys stay if that fails; unknown `kid` = at most one fetch in 30 s, in task that client cannot cancel. Provider outage never stops start, never makes known key wait. Key types `RSA` and `oct`.

## 5. Hot path stays at its bound

- Bound = floor: bare `epoll` loop that answers each read with same bytes (one `recv`, one `writev`, no other work). `cargo bench` runs it beside Data Plane for every scenario. Cost of a request is judged against floor, not against last release.
- Cached snippet without placeholder to fill: one `recv`, one `writev`, no heap allocation, no write to memory another core reads. Body goes out as slice of cached content, never copied.
- Hit is answered from worker's own slots (`DeliveryCache::near`), inside one synchronous call that ends in `try_write_vectored`. No reference count, no moka access log. Every 64th hit of a slot goes through moka so it still sees use. All threads' slots together hold at most 1/8 of byte budget.
- Work that depends on entry alone is done at load, not per request: placeholder positions (`Template::compile`, one forward pass, worst case O(N)), ETag of unrendered content.
- Request with Q query bytes, K distinct keys, P placeholders costs O(Q log K + P): no scan, no copy of literal text. Query pair without `%` or `+` is borrowed, not decoded. Body length comes from keys (`Template::rendered_len`), not from walking pieces. Body = slices of content and of values; pieces beyond `MAX_PIECES` are joined. Slices beat one joined buffer: measured.
- Memory of one response does not grow with its length. Pieces that fit in `MAX_JOINED` are joined and go out in one write; longer body goes out in `STEP` writes (`Reply::send_rest`), worker yields between them. Both sizes are measured under BBR. Up to 1 MiB, small steps cost more CPU: each write wakes reader. Longer single write outgrows BBR window and waits for ACKs, which kernel handles only every 16 segments (about 1 MiB) while write runs; step ends write, so ACKs are handled. Keep `STEP` below 65,160 bytes, largest segment at MTU 1500: 64 KiB spills into second segment, up to twice the CPU. CUBIC and Reno keep larger window, so steps gain less there. Change either size = measure 200 KB to 30 MB under BBR and CUBIC, over loopback and Docker bridge, several value lengths, second copy of old binary as noise reference. Never build rendered body whole: 10 KB template times 15 KB value = 30 MB, 1 MB template = 3 GB.
- Short copies and compares of known length go through arrays (`RouteId::as_bytes`, `Tag`, fixed text in `http::head`), so compiler does them in place. musl `memcpy`/`memcmp` are slow for short runs: call plus byte loop. Profile shows them = new short copy of unknown length crept in.
- One worker thread per listener, each a single-threaded runtime (`spawn_workers`); connection stays on core that accepted it. Workers do no database I/O: on miss, worker runs `get_or_load`, and only fetch and `CachedSnippet::new` run on `DeliveryState::loader` runtime.
- Read with `stream.read`, not `readable` plus `try_read`: second form costs extra `recv` per request.
- Per connection, made once: one timer (re-armed when it fires early) and one `stop.changed()` future. Neither is rebuilt per request; a new `changed` takes a lock shared by all workers.
- Miss = 1 round trip.
- Global allocator = mimalloc, set in `lib.rs` for every target so tests and benches measure what ships. musl's own allocator takes one lock for all threads and cuts throughput by more than half. Bindings = Microsoft's own (`contrib/rust` in mimalloc repo), git dependency on release tag, no features: default build, not `secure`. Update = move tag.
- Data Plane binds one `SO_REUSEPORT` socket per CPU.
- Measure with `cargo bench`: worker CPU per request by scenario, best of interleaved rounds, next to floor. Judge change by `over` and `ratio` columns; requests per second depend on client and neighbors. Kernel column = TCP stack, and on loopback over half of it is delivering response to client's socket. Reference, musl on shared 2.3 GHz Xeon, ratio to floor: forged id, `304`, 20 KiB static 1.05 to 1.3; 20 KiB with 8 placeholders 1.5.

## 6. Claims that matter are tested

- Wire behavior of Data Plane (framing, refusals, keep-alive, shutdown): `src/delivery/tests.rs`, real sockets, filled cache, no database.
- Behavior change needs test in `tests/acceptance.rs`: real PostgreSQL via testcontainers, both planes over HTTP. Image tag `POSTGRES_TAG` = oldest supported major.
- Must stay green whatever else changes: `cross_thread_invalidation`, `tolerant_rendering`, `content_addressed_delivery`, `infinite_ledger` (100 edits = 101 rows), `forged_ids_are_rejected_by_the_data_plane`.
- Performance harness (`tests/performance_harness.rs`, ignored tests): peak load, then forged-id flood with concurrent writes. CI runs it on `x86_64-unknown-linux-musl`, the build the image ships. Thresholds = `PERF_*` variables; canonical set in `performance-harness.yml`. Report: `target/performance-harness-report.json`.
- Flamegraphs: feature `profiling`, Cargo profile `profiling`; settings `PERF_FLAMEGRAPH_*` in `tests/performance_harness/profiling.rs`; output `target/flamegraphs/peak.svg`, `adversarial.svg`. Built on glibc target: pprof on static musl unwinds almost no frames.
- Frontend tests run under `node --test` through `frontend/scripts/run-suite.mjs`, which fails on empty suite. `src/lib/*.test.ts`, `src/kit/*.test.ts` cover pure core; `src/public-assets.test.ts` checks files under `public/`, which no build step parses. Helper file name must not match Node test discovery (`*.test.*`, `test-*`, `test/`).
- New assertion: reintroduce defect, see test fail, then keep it.
- `docker-publish.yml` runs `.github/smoke.sh` on each built image before push: read-only root, no capabilities, create through Control Plane, fetch from Data Plane. It follows green `Quality Gate` on `main` only.
- `npm run verify` = lint, test, build. Only way workflows and `Dockerfile` produce `frontend/dist`. No bare `npm run build` there.

## 7. Least code, least runtime

- Runs on Linux only. No code, CI job or binary for another system.
- First check problem exists, then simplest design. Prefer deleting to adding. One implementation per concern. Abstraction only for second real use.
- Invalid states unrepresentable. Errors: `thiserror` types, `anyhow` at boundary, never swallowed. `ApiError::Internal` logs cause, returns opaque body.
- Dependencies latest stable; no unused crate or feature. `cargo machete` finds unused crates by name only; `cargo tree -e features -i <crate>` shows which feature pulls a crate. Actions pinned to `v{major}`. `typescript` stays `~6.0` while `typescript-eslint` rejects 7.
- Rust version in `rust-toolchain.toml`, `Cargo.toml` `rust-version`, `Dockerfile`: change together. Node version in `Dockerfile` and `.github/actions/frontend/action.yml`: same.
- `pprof` = dev-dependency; release binary never links it.
- Image = `scratch` plus static musl `/serval` plus CA bundle, one layer, uid 65532; runs read-only with no capabilities. New runtime file only if binary cannot run without it. No glibc: it puts far more C in process than musl. arm64 binary is non-PIE (Rust aarch64 musl has no static-pie); accepted.
- `Dockerfile` = only build recipe. Image and release binaries both come out of it (`build-binaries.yml` exports image root).

## Dashboard

- `frontend/src/lib/` = pure core: imports nothing outside itself (npm fine), `.ts` extensions, runs unbundled under `node --test`. `draft.ts` (what composer holds, what edit sends), `kinds.ts`, `errors.ts`, `format.ts`.
- Look and small controls = `frontend/src/kit/`, same files as in Lynx, Eider and Nuthatch. Read its `README.md` before any screen work. Change there = same change in all four. App's own CSS (`src/index.css`) stays tiny: new class only when kit has none. No Tailwind, no web font, no second icon set.
- Import kit through `#kit/` (`imports` in `package.json`).
- Icon = kind of snippet, from content type, else extension in title, else plain text (`lib/kinds.ts`). Nothing stored for it. Tone = which snippet, from its id.
- Version mark = `Patches` from `target_hash`: same text, same mark. Editor shows on it only when someone else.
- Version row leads with `target_hash` (`Slip`): it says which text. Number says only order, so it stands below, with editor when someone else.
- `Composer` = one form for new snippet and edit. Edit sends changed fields only (`changesFrom`): same text sent again = needless version.
- User shows as email from `/api/me` for self, first 8 characters of id for others. Full id always copyable (`UserId`, menus).
- `src/face.tsx` and `public/favicon.svg` hold same shapes; test compares them.
- Derive, never store what render can compute. `react-hooks` lint complaint = change state shape; no `eslint-disable`.
- Every request goes through `api.ts`. No `fetch` elsewhere. Dashboard never calls Data Plane.
- Delivery link = `deliveryUrl(id)`: `data_plane_url` from `GET /api/auth-info`, else build-time `VITE_DATA_PLANE_URL`, else port `3000` on dashboard host. No hardcoded origin.
- Cursor is black box: store, send back, never parse. After create, update or restore: `changed("snippets")`, first page of every list is read again and `renew` keeps pages after it.
- `version_number` comes from server, never from array position.
- Every read = `Source` in `frontend/src/sources.ts`, shown by `useAnswer`. No loading flag, no fetch in component. Rules for old and fresh answers and for parts of unknown height: kit README, "What takes time".
- Snippet page: head at once from pressed row (router `state`), then details and text together (one source), text in `Unroll`. First page's sources (`sourcesOf`) are read before first render, beside sign-in check: new page = add it there.
- New page starts at top (`usePlace`), same page with other filters stays. Back and Forward keep place: needs list on screen in same frame, so remembered list.
- Search and user live in address (`lib/filters.ts`), so Back, reload and bookmark keep them. Router state (`SnippetState`) takes that address to snippet page for its back arrow, and through edit. Admin starts with everyone's snippets and narrows by `Whose` (kit) beside heading, same as in Lynx.
- Restore shows only where text differs from live one (`history[0]`), so row without it = what snippet serves now. No label for it: newest stands first.
- Only `ApiError` message reaches user (`messageOf`).
- Repeated placeholder (64 times or more) gets advice under composer, not validation: submit unchanged, server accepts any template. Advice = `Note tone="warn"`, role `note`: it changes while user types, so screen reader finds it through `aria-describedby` and is not interrupted.
- `lib/template-cost.ts` repeats two server facts: placeholder grammar (`src/renderer.rs`) and `MAX_HEAD` (`src/delivery/http.rs`). `lib/placeholder-cases.json` tests grammar on both sides: grammar case goes there. It scans on every edit: time change in real browsers, not Node. Chromium copies string to bytes slower than whole scan takes.
- Say `link`, not delivery URL. Number on screen has its condition.
- No client-side tracking.

## Commands

```bash
cargo fmt --all -- --check
cargo clippy --all-features --all-targets -- -D warnings
DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres SERVAL_SERVER_SECRET=$(openssl rand -hex 32) cargo run
cargo test                                                                 # unit
cargo test --features integration -- --test-threads=1                      # unit and acceptance, needs Docker
docker build -t serval:dev . && .github/smoke.sh serval:dev                # image as shipped
cargo bench                                                                # Data Plane CPU per request
cargo test --release --features integration --test performance_harness -- --ignored --nocapture
RUSTFLAGS="-C force-frame-pointers=yes" cargo test --profile profiling --features integration,profiling \
  --test performance_harness representative_hot_path_flamegraphs -- --ignored --nocapture
cd frontend && npm ci && npm run verify                                    # lint, test, build
```

`build.rs` runs `npm ci` (when `node_modules` missing) and `npm run build`, then cargo embeds `frontend/dist`. `SERVAL_SKIP_FRONTEND_BUILD=1` skips it; missing `dist` gets placeholder page. `npm run dev` proxies `/api` to `localhost:8080`.

## Layout

| Path | Concern |
|---|---|
| `src/main.rs` | CLI (`serve`, `admin`), wiring of both planes, listeners |
| `src/config.rs` | Environment variables, validation |
| `src/crypto.rs` | `IdSigner`: ids, MAC, ETag, cursor MAC |
| `migrations/` | Database schema |
| `src/db/` | Pools, migrations at start, models, `Repository` queries |
| `src/cache.rs` | `DeliveryCache` |
| `src/delivery/` | Data Plane: accept loop, workers, request handling; `http.rs` = wire format |
| `src/renderer.rs` | `Template`: placeholder compile, resolve, output piece by piece |
| `src/api/` | Control Plane: routes, handlers, `Caller`, cursors, embedded assets |
| `src/auth/` | Auth modes, token validation, key set cache |
| `tests/`, `benches/` | Acceptance suite, upgrade from an older database, performance harness, CPU-per-request benchmark |
| `frontend/src/lib/` | Pure core |
| `frontend/src/kit/` | Look shared with Lynx and Eider |
| `frontend/src/` | API client, sign-in, screens |
| `.github/skills` | Submodule of [BTreeMap/SKILLs](https://github.com/BTreeMap/SKILLs), read-only here; `.claude/skills` links to it; `sync-skills.yml` advances it |

## Commits

Conventional Commits. Imperative, capitalized subject, 70 characters max. Body wrapped at 72, says why. See [git-commit](.github/skills/git-commit/SKILL.md) skill (`git submodule update --init`). Small commits, each one builds. End every commit with:

```text
Co-authored-by: Joe Fang <25814618+MinecraftFuns@users.noreply.github.com>
Co-Authored-By: Claude <noreply@anthropic.com>
```

No tool, session or tracking links in commit messages.
