-- The server limits lengths. Widening varchar to text rewrites no table.

ALTER TABLE content_blocks ALTER hash_id TYPE text;
ALTER TABLE routes
    ALTER id TYPE text,
    ALTER target_hash TYPE text,
    ALTER content_type TYPE text,
    ALTER title TYPE text,
    ALTER owner_id TYPE text;
ALTER TABLE pointer_history
    ALTER route_id TYPE text,
    ALTER target_hash TYPE text,
    ALTER editor_id TYPE text;
ALTER TABLE users ALTER id TYPE text;
