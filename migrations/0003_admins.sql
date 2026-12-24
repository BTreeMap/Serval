-- Only admins need a row.

CREATE TABLE admins (id text PRIMARY KEY);
INSERT INTO admins SELECT id FROM users WHERE is_admin;
DROP TABLE users;
