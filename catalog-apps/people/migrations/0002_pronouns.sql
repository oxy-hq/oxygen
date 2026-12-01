-- Release 2: pronouns on the employee record. Applied to every install when
-- the catalog app's release goes live, each in its own org.
ALTER TABLE employees ADD COLUMN pronouns text;
