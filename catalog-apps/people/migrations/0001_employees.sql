-- People: the same tables in every org that installs the app.
--
-- Who someone is, where they work and as what (people, locations, positions,
-- assignments) belong to the platform and are read through `ctx.org`. These
-- tables hold only what the platform does not: the employee record, keyed by
-- the platform's user id, never a copy of a name or a location.

-- What an org may call things. Each row has a fixed `code` the app ships and
-- reports read; an org renames the label or hides a row, it never changes
-- the code.
CREATE TABLE employment_types (
  code   text PRIMARY KEY,
  label  text NOT NULL,
  active boolean NOT NULL DEFAULT true
);
INSERT INTO employment_types (code, label) VALUES
  ('full_time', 'Full-time'),
  ('part_time', 'Part-time'),
  ('seasonal', 'Seasonal'),
  ('contractor', 'Contractor');

CREATE TABLE end_reasons (
  code      text PRIMARY KEY,
  label     text NOT NULL,
  voluntary boolean NOT NULL,
  active    boolean NOT NULL DEFAULT true
);
INSERT INTO end_reasons (code, label, voluntary) VALUES
  ('resigned', 'Resigned', true),
  ('job_abandonment', 'Job abandonment', true),
  ('end_of_season', 'End of season', false),
  ('laid_off', 'Laid off', false),
  ('terminated', 'Terminated', false);

-- The employee record: one per person in this org.
CREATE TABLE employees (
  user_id         uuid PRIMARY KEY,
  employee_number text UNIQUE,
  preferred_name  text,
  work_phone      text,
  updated_at      timestamptz NOT NULL DEFAULT now(),
  updated_by      uuid
);

-- Personal details: HR and the person themselves.
CREATE TABLE employee_personal (
  user_id        uuid PRIMARY KEY REFERENCES employees (user_id) ON DELETE CASCADE,
  legal_name     text,
  birth_date     date,
  personal_email text,
  personal_phone text,
  address        text,
  updated_at     timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE emergency_contacts (
  id           uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id      uuid NOT NULL REFERENCES employees (user_id) ON DELETE CASCADE,
  name         text NOT NULL,
  relationship text,
  phone        text NOT NULL,
  created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX emergency_contacts_user ON emergency_contacts (user_id);

-- A span of employment. A rehire is a new row; status is worked out from the
-- dates (an end in the future is a termination already scheduled), so there is
-- no status column to go stale.
CREATE TABLE employments (
  id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id         uuid NOT NULL REFERENCES employees (user_id) ON DELETE CASCADE,
  started_on      date NOT NULL,
  ended_on        date,
  type_code       text NOT NULL REFERENCES employment_types (code),
  pay_basis       text NOT NULL DEFAULT 'hourly' CHECK (pay_basis IN ('hourly', 'salaried')),
  end_reason_code text REFERENCES end_reasons (code),
  rehire_eligible boolean,
  created_at      timestamptz NOT NULL DEFAULT now(),
  created_by      uuid,
  CHECK (ended_on IS NULL OR ended_on >= started_on),
  CHECK ((ended_on IS NULL) = (end_reason_code IS NULL))
);
CREATE INDEX employments_user ON employments (user_id, started_on DESC);
-- One open span per person.
CREATE UNIQUE INDEX employments_one_open ON employments (user_id) WHERE ended_on IS NULL;
