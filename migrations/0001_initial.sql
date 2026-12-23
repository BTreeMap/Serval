-- A database from before migrations holds all or most of this already, so every statement accepts what it
-- finds. The ones after a table bring that table up to date where Serval 0.0.3 made it.

CREATE TABLE IF NOT EXISTS content_blocks (
    hash_id varchar(64) PRIMARY KEY,
    content text NOT NULL
);

CREATE TABLE IF NOT EXISTS routes (
    id varchar(64) PRIMARY KEY,
    target_hash varchar(64) NOT NULL REFERENCES content_blocks (hash_id),
    content_type varchar(255) NOT NULL DEFAULT 'text/plain; charset=utf-8',
    title varchar(255),
    description text,
    owner_id varchar(255)
);

CREATE INDEX IF NOT EXISTS routes_owner_id_idx ON routes (owner_id, id);

CREATE TABLE IF NOT EXISTS pointer_history (
    id bigserial PRIMARY KEY,
    route_id varchar(64) NOT NULL REFERENCES routes (id),
    target_hash varchar(64) NOT NULL REFERENCES content_blocks (hash_id),
    editor_id varchar(255) NOT NULL,
    changed_at timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE pointer_history ALTER COLUMN id TYPE bigint;
ALTER SEQUENCE pointer_history_id_seq AS bigint;
DROP INDEX IF EXISTS pointer_history_route_changed_idx;

CREATE INDEX IF NOT EXISTS pointer_history_route_changed_id_idx
    ON pointer_history (route_id, changed_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS pointer_history_route_target_hash_idx ON pointer_history (route_id, target_hash);

CREATE TABLE IF NOT EXISTS users (
    id varchar(255) PRIMARY KEY,
    is_admin boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    last_seen_at timestamptz NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS users_admin_last_seen_idx ON users (last_seen_at DESC)
    INCLUDE (id, created_at) WHERE is_admin = true;
