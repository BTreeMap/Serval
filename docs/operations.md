# Serval operations

Serval is a single process with two HTTP listeners on top of a PostgreSQL database. The control plane (port 8080) serves the dashboard and the JSON API, and authenticates every caller. The data plane (port 3000) serves snippets by URL without authentication: each URL is a capability, so whoever holds it can read the snippet.

This document covers deployment, access control, caching, recovery and configuration. The [README](../README.md) covers the first start, and [api.md](api.md) the endpoints.

## Deployment model

Both planes run in one process because they share one in-memory cache. An edit evicts the snippet from this cache before the API call returns, so the data plane never serves the old version once an edit is acknowledged. The cost of this design is that Serval does not scale out: a second process on the same database would have a cache of its own and keep serving text that the first one has replaced. Run one process per database.

The two planes can be exposed separately, and only the data plane has to be public. It therefore runs with less privilege than the control plane:

- It answers `GET` and `HEAD` only, and refuses any request with a body.
- It verifies a URL cryptographically before it touches the cache or the database.
- Its database connections set `default_transaction_read_only`, so PostgreSQL itself refuses a write from this side.

Neither listener terminates TLS or speaks HTTP/2, so each needs a reverse proxy or a tunnel in front of it that reaches Serval over HTTP/1.1. The compose file publishes both ports on `127.0.0.1` only, for a proxy on the same host.

The image contains one static binary and a CA bundle, and runs as uid 65532 with a read-only root filesystem and no capabilities. It is built for `linux/amd64` and `linux/arm64`, and each [release](https://github.com/BTreeMap/Serval/releases) also has the binaries.

## Authentication

`AUTH_MODE` selects how the control plane authenticates a request.

| Mode | Credential | Use |
|---|---|---|
| `none` | None. Every request acts as one shared admin, `local-dev` | Trials, or a port that nobody else can reach |
| `oauth` | JWT in `Authorization: Bearer` | Any OpenID Connect provider |
| `cloudflare` | JWT in `Cf-Access-Jwt-Assertion` | A dashboard behind Cloudflare Access |

In both token modes Serval checks the signature, issuer, audience and expiry of the token against the provider's key set, and refuses a token that lacks one of these claims or `sub`. Some providers leave the audience out of access tokens; configure them to include the value of `OAUTH_AUDIENCE`. Serval uses the RSA keys in the set and skips elliptic-curve keys, so the provider has to sign with an RSA algorithm such as RS256.

Serval fetches the key set at startup and then once an hour, which bounds how long a key stays valid after the provider withdrew it. A token that names an unknown key also causes a fetch, but at most one in 30 seconds. So a new key works after at most that time, and forged tokens cannot flood the provider.

An outage of the provider does not stop Serval. It keeps the keys it has, tries again every 30 seconds, and starts without any if it has to: snippet URLs need no provider, and sign-in works once the keys are there.

A user is identified by the `sub` claim alone. The dashboard displays the `email` claim of the caller's own token, which Serval neither stores nor logs.

### OpenID Connect

```bash
AUTH_MODE=oauth
OAUTH_ISSUER=https://auth.example.com/realms/serval
OAUTH_AUDIENCE=serval
OAUTH_CLIENT_ID=serval
OAUTH_REDIRECT_URI=https://serval.example.com/auth/callback
```

Register Serval as a public client that uses the authorization code flow with PKCE. The browser runs this flow, and the server only validates the resulting token, so there is no client secret to configure. Serval discovers the key set from the issuer unless `OAUTH_JWKS_URL` names it.

### Cloudflare Access

```bash
AUTH_MODE=cloudflare
CLOUDFLARE_TEAM_DOMAIN=https://your-team.cloudflareaccess.com
CLOUDFLARE_AUDIENCE=<Application Audience (AUD) tag>
```

Create an Access application for the control plane's hostname and copy its AUD tag. Cloudflare authenticates the user and adds the signed header to each request, so a request that reaches port 8080 by another route lacks a valid header and gets 401. When a session of Cloudflare Access ends while the dashboard is open, the dashboard asks for a reload, which brings back the sign-in and keeps what was typed.

## Authorization

A snippet belongs to the user who created it.

| Operation | Permitted to |
|---|---|
| List and search | Every user for their own snippets, admins for all snippets |
| Open, edit and restore through the control plane | The snippet's owner and admins |

The admin role is stored in Serval's database and can only be changed with the CLI. No token claim grants it, so a change at the identity provider cannot create an admin.

```bash
docker compose exec serval /serval admin promote <user-id>
docker compose exec serval /serval admin demote <user-id>
docker compose exec serval /serval admin list
```

## URLs

The id in a URL is 64 characters of base64url that encode a 256-bit prefix and a 128-bit MAC, whose key is derived from `SERVAL_SERVER_SECRET`. The prefix takes one of two forms:

- The id of a snippet has a random prefix, and always refers to its current version.
- The id of a version, called `target_hash` in the API, has the BLAKE3 hash of the text as its prefix, and always refers to the same bytes.

The data plane checks the MAC before any lookup, and answers a failed check with the same 404 as an unknown id. A flood of guessed URLs therefore costs one MAC computation per request, and no cache or database work.

In exchange, every URL depends on the secret. If `SERVAL_SERVER_SECRET` is lost or replaced, all issued URLs stop working, and there is no procedure to rotate it.

## Caching

| URL | `Cache-Control` | `ETag` changes with |
|---|---|---|
| Snippet | `no-cache` | The version, the content type, and the query string if the text has a placeholder |
| Version | `public, max-age=31536000, immutable` | Nothing |

A CDN may store a snippet but has to revalidate it on every request, which Serval answers with 304 and no body as long as nothing has changed. An edit is thus visible through a CDN at once, at the cost of one round trip to Serval per request. A version never changes, and can be cached for a year without revalidation.

The dashboard's files are compressed when the image is built. A browser keeps those under `/assets/` for good, because their names contain a hash of their content.

## Rendering and output safety

Serval replaces `{{name}}` with the URL-decoded value of `name` in the query string. It does not escape the value, because it does not know the syntax of the surrounding text. Whoever writes the query string therefore controls that part of the output, and a client that executes the result should only request URLs from a source it trusts.

To protect browsers, every response has `X-Content-Type-Options: nosniff`, `Content-Security-Policy: default-src 'none'; sandbox` and `Referrer-Policy: no-referrer`. With these headers a browser that opens the URL does not run the text as a script or a page, whatever its content type, and does not pass the URL on as a referrer.

## Storage

Snippets and versions are append-only: every edit or restore that changes the text adds a version, and nothing is ever deleted. Versions with the same text share one stored copy, so the database grows with the amount of distinct text ever saved.

An edit is committed before the API call returns. On SIGTERM, which `docker stop` sends, or SIGINT, Serval gives open requests three seconds to finish.

## Backup and recovery

A complete backup consists of the database and `SERVAL_SERVER_SECRET`, because the ids in the database are valid only under that secret. The dump can run while Serval serves requests:

```bash
docker compose exec -T postgres pg_dump -U serval -Fc serval > serval.dump
```

To restore, stop Serval first, so that no cached snippet outlives the data it came from:

```bash
docker compose stop serval
docker compose exec -T postgres pg_restore -U serval -d serval --clean --if-exists < serval.dump
docker compose start serval
```

## Upgrades

`docker compose pull` and `docker compose up -d` install the newest version of the main branch. To follow releases, or to stay on one version, set `SERVAL_IMAGE_TAG` in `.env`:

| Tag | Image |
|---|---|
| `latest` | The newest version of the main branch (default) |
| `stable` | The highest release |
| `0.1` | The highest release of the 0.1 series |
| `0.1.0` | The newest release numbered 0.1.0 |
| `0.1.0-20261226-1a2b3c4` | Exactly this version |

The [releases page](https://github.com/BTreeMap/Serval/releases) lists every version. `docker compose exec serval /serval --version` prints the one in use.

Serval applies its schema migrations when it starts and records them in the database. An older image refuses to start on a database that a newer one has migrated, so take a backup before an upgrade: restoring it is the only way back.

## Limits

| Resource | Limit | Beyond it |
|---|---|---|
| Body of an API request | 16 MiB | 413 |
| Text of a snippet | 8 MiB | 400 |
| `title`, `content_type` | 1,024 bytes | 400 |
| `description` | 16 KiB | 400 |
| Text of a search | 1,024 bytes | 400 |
| Request line and headers on the data plane | 16 KiB, 64 headers | 431, and the connection closes |
| Time to send a request's headers | 30 s | The connection closes |
| Idle time between requests | 120 s | The connection closes |
| Time that a response may be blocked on a slow client | 30 s | The connection closes |

The dashboard allows a quarter of each length, counted in UTF-16 units. A unit takes at most 3 bytes, so the API accepts whatever the dashboard does. A text of very many lines is slow to edit in the browser: on a machine with two cores, Chrome 161 took 0.7 s to show 8,000 lines in the dashboard's text field and 7 s for 32,000, because this time grows with the square of the number of lines. The API and the data plane have no such cost.

A search has no index, because an index would slow every new snippet down. It reads titles and ids, newest first, until it has filled a page. If nothing matches it reads them all, which took 9 ms with 20,000 snippets on PostgreSQL 16.

A response can be larger than the snippet, because a value is copied into every placeholder with its name: a snippet that repeats one placeholder 1,000 times can return about 16 MB. Serval streams such a response in pieces, so its memory use does not grow with the length.

## Configuration

The compose file sets `DATABASE_URL` and passes every other variable in `.env` to Serval. `docker compose up -d` applies a change. Without Docker, Serval reads environment variables, and a `.env` file in its working directory if there is one. A malformed value stops it at startup.

| Variable | Default | Meaning |
|---|---|---|
| `DATABASE_URL` | required | PostgreSQL 16 or later |
| `SERVAL_SERVER_SECRET` | required | At least 32 characters. Root of the keys for URLs, ETags and page cursors. Permanent |
| `DATA_PLANE_PUBLIC_URL` | none | Public origin of the data plane, such as `https://text.example.com`, for the links in the dashboard. Without it the dashboard assumes port 3000 on its own host |
| `CONTROL_PLANE_ADDR` | `[::]:8080` | Listen address of the control plane. `[::]` is every interface, over IPv4 and IPv6 |
| `DATA_PLANE_ADDR` | `[::]:3000` | Listen address of the data plane |
| `DATABASE_MAX_CONNECTIONS` | `16` | Connections per pool. Each plane has its own pool |
| `CACHE_BYTE_BUDGET` | `33554432` | Size of the snippet cache in bytes. Copies held by worker threads can add up to an eighth of it |
| `RUST_LOG` | `info` | Log filter |
| `AUTH_MODE` | `none` | `none`, `oauth` or `cloudflare` |
| `OAUTH_ISSUER` | required for `oauth` | Expected `iss` claim, compared exactly |
| `OAUTH_AUDIENCE` | required for `oauth` | Expected `aud` claim |
| `OAUTH_JWKS_URL` | discovered | The provider's key set |
| `OAUTH_CLIENT_ID` | required for `oauth` | Client id of the dashboard |
| `OAUTH_REDIRECT_URI` | required for `oauth` | `https://<dashboard host>/auth/callback` |
| `OAUTH_SCOPES` | `openid profile email` | Scopes that the dashboard requests |
| `CLOUDFLARE_TEAM_DOMAIN` | required for `cloudflare` | `https://<team>.cloudflareaccess.com` |
| `CLOUDFLARE_AUDIENCE` | required for `cloudflare` | AUD tag of the Access application |
