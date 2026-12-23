CREATE TABLE public.content_blocks (
    hash_id character varying(64) NOT NULL,
    content text NOT NULL
);

CREATE TABLE public.pointer_history (
    id integer NOT NULL,
    route_id character varying(64) NOT NULL,
    target_hash character varying(64) NOT NULL,
    editor_id character varying(255) NOT NULL,
    changed_at timestamp with time zone DEFAULT now() NOT NULL
);

CREATE SEQUENCE public.pointer_history_id_seq
    AS integer
    START WITH 1
    INCREMENT BY 1
    NO MINVALUE
    NO MAXVALUE
    CACHE 1;

ALTER SEQUENCE public.pointer_history_id_seq OWNED BY public.pointer_history.id;

CREATE TABLE public.routes (
    id character varying(64) NOT NULL,
    target_hash character varying(64) NOT NULL,
    content_type character varying(255) DEFAULT 'text/plain; charset=utf-8'::character varying NOT NULL,
    title character varying(255),
    description text,
    owner_id character varying(255)
);

CREATE TABLE public.users (
    id character varying(255) NOT NULL,
    is_admin boolean DEFAULT false NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    last_seen_at timestamp with time zone DEFAULT now() NOT NULL
);

ALTER TABLE ONLY public.pointer_history ALTER COLUMN id SET DEFAULT nextval('public.pointer_history_id_seq'::regclass);

INSERT INTO public.content_blocks VALUES ('aq9K6BJ43at2YhFFZEKJyPUJ5X2LU0fBBzpA-AluXFaQIVpraEEoJLrf5j30SJok', 'hello {{name}}');
INSERT INTO public.content_blocks VALUES ('peaTNIwBufqPW7gS3r4sH_yLeuYkKaBcoHfV6iz5FBIDvbowCtrhD0SiGfaCtvBt', 'hi {{name}}');

INSERT INTO public.pointer_history VALUES (1, 'T6U-cHwE6cpUBNAKs95CoxWxn2tYmxOWScwgm12EuqjDrtsNLvymIV9WkHeaYtdP', 'aq9K6BJ43at2YhFFZEKJyPUJ5X2LU0fBBzpA-AluXFaQIVpraEEoJLrf5j30SJok', 'local-dev', '2026-12-23 03:15:00.638474+00');
INSERT INTO public.pointer_history VALUES (2, 'T6U-cHwE6cpUBNAKs95CoxWxn2tYmxOWScwgm12EuqjDrtsNLvymIV9WkHeaYtdP', 'peaTNIwBufqPW7gS3r4sH_yLeuYkKaBcoHfV6iz5FBIDvbowCtrhD0SiGfaCtvBt', 'local-dev', '2026-12-23 03:15:00.738631+00');

INSERT INTO public.routes VALUES ('T6U-cHwE6cpUBNAKs95CoxWxn2tYmxOWScwgm12EuqjDrtsNLvymIV9WkHeaYtdP', 'peaTNIwBufqPW7gS3r4sH_yLeuYkKaBcoHfV6iz5FBIDvbowCtrhD0SiGfaCtvBt', 'text/plain; charset=utf-8', 'Greeting', NULL, 'local-dev');

INSERT INTO public.users VALUES ('local-dev', false, '2026-12-23 03:15:00.637797+00', '2026-12-23 03:15:00.732111+00');

SELECT pg_catalog.setval('public.pointer_history_id_seq', 2, true);

ALTER TABLE ONLY public.content_blocks
    ADD CONSTRAINT content_blocks_pkey PRIMARY KEY (hash_id);

ALTER TABLE ONLY public.pointer_history
    ADD CONSTRAINT pointer_history_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.routes
    ADD CONSTRAINT routes_pkey PRIMARY KEY (id);

ALTER TABLE ONLY public.users
    ADD CONSTRAINT users_pkey PRIMARY KEY (id);

CREATE INDEX pointer_history_route_changed_idx ON public.pointer_history USING btree (route_id, changed_at);

ALTER TABLE ONLY public.pointer_history
    ADD CONSTRAINT pointer_history_route_id_fkey FOREIGN KEY (route_id) REFERENCES public.routes(id);

ALTER TABLE ONLY public.pointer_history
    ADD CONSTRAINT pointer_history_target_hash_fkey FOREIGN KEY (target_hash) REFERENCES public.content_blocks(hash_id);

ALTER TABLE ONLY public.routes
    ADD CONSTRAINT routes_target_hash_fkey FOREIGN KEY (target_hash) REFERENCES public.content_blocks(hash_id);

