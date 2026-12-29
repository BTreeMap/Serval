# Serval API

The control plane (port 8080) offers a JSON API to write and inspect snippets, and the data plane (port 3000) serves them. [operations.md](operations.md) describes authentication, ids and caching.

## Conventions

Every endpoint under `/api` except `/api/auth-info` needs the credential of the configured `AUTH_MODE`. With `oauth`, send the token as `Authorization: Bearer <token>`. The API sends no CORS headers, so browsers allow calls from its own origin only.

Requests and responses are JSON, and timestamps are RFC 3339. An error has the form `{"error": "<message>"}`.

| Status | Meaning |
|---|---|
| 400 | A malformed id, field, limit or cursor, a field that is missing, a field or search that is too long, or a body not declared as `application/json` |
| 401 | A missing or invalid credential |
| 403 | The caller is neither the owner nor an admin |
| 404 | No such snippet or version |
| 413 | The body is larger than 16 MiB |

Lists return pages of up to `limit` entries, newest first, where `limit` defaults to 50, and a larger one counts as 50. A page that has a successor comes with an opaque, signed cursor, which the client sends back as `cursor` to get the next one.

## Control plane

| Method and path | Effect |
|---|---|
| `GET /api/auth-info` | The authentication mode and the public settings that the dashboard needs |
| `GET /api/me` | The caller's `user_id` and `is_admin`, and the `email` in the token if there is one |
| `GET /api/snippets` | The caller's snippets, or everyone's for an admin, by time of the newest version |
| `POST /api/snippets` | Creates a snippet and returns 201 with its `id` |
| `GET /api/snippets/{id}` | Metadata and the newest page of versions |
| `PATCH /api/snippets/{id}` | Changes the fields that are present |
| `GET /api/snippets/{id}/history` | Older versions |
| `GET /api/snippets/{id}/versions/{hash}` | The text of one version |
| `POST /api/snippets/{id}/restore` | Makes an earlier version current |

Two parameters narrow the list of snippets. Send them again with each cursor:

| Parameter | Matches |
|---|---|
| `q` | Part of the title, ignoring case, or of the id, case-sensitive |
| `owner_id` | The owner's id. Another user's id gives an empty list, except to an admin |

A snippet has a `content` and, optionally, a `title`, a `description` and a `content_type`, which defaults to `text/plain; charset=utf-8`. An empty string clears a title or a description, and brings back the default type.

A `PATCH` is atomic: either every field in it is saved or none. It adds a version when it changes the text, and none when it changes only the other fields. A restore also adds a version, which points to the earlier text, so the history stays complete. Neither adds one for the text that is current already, so a client that got no answer can send the same request again. When either call returns, the data plane already serves the new state.

```bash
# Create a snippet. The response has its id.
curl -X POST http://localhost:8080/api/snippets \
  -H 'Content-Type: application/json' \
  -d '{"title": "greeting", "content": "Hello {{name}} on {{port}}"}'

# Publish a new version.
curl -X PATCH http://localhost:8080/api/snippets/<id> \
  -H 'Content-Type: application/json' \
  -d '{"content": "Goodbye {{name}}"}'

# List its versions. Each has a target_hash.
curl http://localhost:8080/api/snippets/<id>

# Return to the first one.
curl -X POST http://localhost:8080/api/snippets/<id>/restore \
  -H 'Content-Type: application/json' \
  -d '{"target_hash": "<hash>"}'
```

## Data plane

```bash
curl 'http://localhost:3000/<id>?name=world&port=8080'
# Hello world on 8080
```

`GET /<id>` returns the current version of a snippet, and `GET /<hash>`, with the `target_hash` of a version, returns exactly that version. Both also accept `HEAD`, and neither needs a credential.

A placeholder is `{{name}}`, where the name consists of ASCII letters, digits and underscores. Serval substitutes the URL-decoded value of the query parameter with that name, without escaping it. If a parameter occurs more than once, the last value counts, and a placeholder without a parameter stays in the text as written.

A file name may follow the id, as in `/<id>/config.yaml`. Its extension then determines the `Content-Type`; the name has no other effect.

| Status | Meaning |
|---|---|
| 200 | The rendered text, with a strong `ETag` |
| 304 | `If-None-Match` names the current state, also as a weak tag or in a list |
| 400 | The request has a body or is not valid HTTP/1.1 |
| 404 | The id is unknown or its signature is invalid |
| 405 | A method other than `GET` and `HEAD` |
| 431 | More than 16 KiB of request line and headers, or more than 64 headers |
