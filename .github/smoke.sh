#!/usr/bin/env bash
# Run an image against PostgreSQL under the hardening the compose file uses,
# create a snippet through the Control Plane and fetch it from the Data Plane.
set -euo pipefail

image="$1"
net="serval-smoke-$$"
trap 'docker rm -f "$net-app" "$net-pg" >/dev/null 2>&1; docker network rm "$net" >/dev/null 2>&1' EXIT

docker network create "$net" >/dev/null
docker run -d --name "$net-pg" --network "$net" \
  -e POSTGRES_USER=serval -e POSTGRES_PASSWORD=serval -e POSTGRES_DB=serval \
  postgres:16-alpine >/dev/null
docker run -d --name "$net-app" --network "$net" -p 127.0.0.1:18080:8080 -p 127.0.0.1:13000:3000 \
  --restart on-failure --read-only --cap-drop ALL --security-opt no-new-privileges \
  -e DATABASE_URL="postgres://serval:serval@$net-pg:5432/serval" \
  -e SERVAL_SERVER_SECRET="$(head -c 32 /dev/urandom | od -An -tx1 | tr -d ' \n')" \
  "$image" >/dev/null

id="$(curl -fsS --noproxy '*' --retry 30 --retry-all-errors --retry-delay 1 \
  -X POST http://127.0.0.1:18080/api/snippets \
  -H 'content-type: application/json' -d '{"content":"hello {{name}}"}' \
  | sed -n 's/.*"id":"\([^"]*\)".*/\1/p')"
body="$(curl -fsS --noproxy '*' "http://127.0.0.1:13000/$id?name=world")"
[ "$body" = "hello world" ] || { echo "unexpected body: $body" >&2; docker logs "$net-app" >&2; exit 1; }
curl -fsS --noproxy '*' -o /dev/null http://127.0.0.1:18080/
echo "smoke test passed"
