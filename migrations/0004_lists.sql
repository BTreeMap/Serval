-- A list reads one page of one index: of an owner, or of everyone. `updated_at` is the time of the newest version.
ALTER TABLE routes ADD COLUMN updated_at timestamptz NOT NULL DEFAULT now();
UPDATE routes SET updated_at = newest.changed_at
FROM (SELECT route_id, max(changed_at) AS changed_at FROM pointer_history GROUP BY route_id) AS newest
WHERE id = route_id;

CREATE INDEX routes_updated_idx ON routes (updated_at DESC, id DESC);
CREATE INDEX routes_owner_updated_idx ON routes (owner_id, updated_at DESC, id DESC);
DROP INDEX routes_owner_id_idx;
