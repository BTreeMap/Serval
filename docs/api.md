# Serval API

Write snippets through the JSON API on port 8080, and read them from port 3000.

The API needs the same sign-in as the dashboard. With `AUTH_MODE=oauth`, send the token as `Authorization: Bearer <token>`.

## Write

```bash
# Create a snippet. The answer has its id.
curl -s -X POST http://localhost:8080/api/snippets \
  -H 'content-type: application/json' \
  -d '{"title":"greeting","content":"Hello {{name}} on {{port}}"}'

# Publish a new version. The next request for it gets this one.
curl -s -X PATCH http://localhost:8080/api/snippets/<id> \
  -H 'content-type: application/json' \
  -d '{"content":"Goodbye {{name}}"}'

# Read the snippet and its newest versions.
curl -s http://localhost:8080/api/snippets/<id>

# Go back to an earlier version, by the target_hash in its history.
curl -s -X POST http://localhost:8080/api/snippets/<id>/restore \
  -H 'content-type: application/json' \
  -d '{"target_hash":"<hash>"}'
```

- A snippet can have a `title`, a `description` and a `content_type`. Send them with `POST` or `PATCH`. A change to these makes no new version.
- `GET /api/snippets` lists your snippets, the latest changed first, and `GET /api/snippets/<id>/history` lists older versions. A page has up to 50. Send its `next_cursor` back as `?cursor=` for the next one.
- A request can have up to 2 MB.

## Read

```bash
curl 'http://localhost:3000/<id>?name=world&port=8080'
# Hello world on 8080
```

- The names of placeholders are letters, digits and underscores. If the query repeats a name, the last value counts. A placeholder without a value stays as it is written.
- Values are URL-decoded and go into the text without escaping.
- Add a file name to choose the content type: `/<id>/config.yaml` is sent as YAML. Only the ending of the name matters.
- `/<hash>`, with the `target_hash` of a version, always returns that version.
