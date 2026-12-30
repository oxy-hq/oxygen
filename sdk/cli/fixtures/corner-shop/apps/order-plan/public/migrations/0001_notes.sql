CREATE TABLE notes (
  id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
  text text NOT NULL,
  priority numeric(3, 1) NOT NULL DEFAULT 1,
  written_at timestamptz NOT NULL DEFAULT now()
);
