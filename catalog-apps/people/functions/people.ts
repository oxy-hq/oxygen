// People — the one function behind every screen. Plain JavaScript in a .ts file:
// `oxyc publish` bundles it with esbuild, which reads it as is; nothing type-checks it.
//
// Who someone is, where they work and as what come from the platform
// (`ctx.org`): the same people, places and positions Settings manages. The
// app's own tables (`migrations/`) hold only the employee record around them,
// keyed by the platform's user id, in the org's own database. Installed into
// many orgs, it reads and writes each org's own store.
//
// Three views, decided here on every call and never by the page:
//
//   company  HR: the app's admins (an org's owner is one). Everyone, and
//            every change, employment too.
//   team     an org member assigned to places, or holding an org-wide
//            position (every place): the people there, read-only, and their
//            own record. Never personal details or emergency contacts.
//   self     everyone else (crew, a member with no position): their own
//            record only.
//
// `ctx.user.reach` is the ceiling and the app only tightens it: the platform
// lets an org member with no position reach every place, and here they see
// themselves.

const today = () => new Date().toISOString().slice(0, 10);

function bad(message, status = 400) {
  return Response.json({ error: message }, { status });
}

/** Active, starting, leaving or former, from the latest span's dates. */
function statusOf(span) {
  if (!span) return "no_record";
  const now = today();
  if (span.started_on > now) return "starting";
  if (span.ended_on && span.ended_on <= now) return "former";
  if (span.ended_on) return "leaving";
  return "active";
}

/** The org's directory, joined into one person per id with their jobs. */
async function directory(ctx) {
  const [{ people }, { places }, { assignments }] = await Promise.all([
    ctx.org.people(),
    ctx.org.places(),
    ctx.org.assignments()
  ]);
  const placeName = new Map(places.map((p) => [p.id, p.name]));
  const jobs = new Map();
  for (const a of assignments) {
    const list = jobs.get(a.user_id) ?? [];
    list.push({
      position: a.role_name,
      location_id: a.location_id,
      location: a.location_id ? placeName.get(a.location_id) ?? null : null
    });
    jobs.set(a.user_id, list);
  }
  return {
    places,
    people: people.map((p) => ({ ...p, jobs: jobs.get(p.id) ?? [] }))
  };
}

/** The caller's view, from who they are in this org. */
//
// HR is the app's admins (an org's owner is one): nothing in the platform marks
// a position as HR, so an org-wide position (an area manager, corporate) is a
// manager of every place, not HR. `locations: null` is every place.
function viewOf(ctx, me) {
  const reach = ctx.user.reach ?? { everywhere: false, via: null, locations: [] };
  if (ctx.user.appRole === "admin" || reach.via === "system") {
    return { name: "company" };
  }
  if (reach.via === "org-wide-position") {
    return { name: "team", locations: null };
  }
  const assigned = reach.everywhere ? [] : reach.locations ?? [];
  if (me && me.kind === "member" && assigned.length > 0) {
    return { name: "team", locations: new Set(assigned) };
  }
  return { name: "self" };
}

/** Everything one call decides access with: the directory, the caller, their view. */
async function access(ctx) {
  const dir = await directory(ctx);
  const me = dir.people.find((p) => p.id === ctx.user.id) ?? null;
  return { ...dir, me, view: viewOf(ctx, me) };
}

/** Whether the caller may see `person`. */
function sees(a, ctx, person) {
  if (person.id === ctx.user.id || a.view.name === "company") return true;
  return (
    a.view.name === "team" &&
    (a.view.locations === null ||
      person.jobs.some((job) => job.location_id && a.view.locations.has(job.location_id)))
  );
}

/** What the caller may do to `userId`'s record, in the view they have. */
//
// Personal details and emergency contacts are the person's and HR's only: a
// manager sees who works where and how they are employed, never a home
// address or a relative's phone. An employee number is HR's to set.
function can(a, ctx, userId) {
  const company = a.view.name === "company";
  const own = userId === ctx.user.id;
  return {
    edit_record: company || own,
    employee_number: company,
    personal: company || own,
    edit_contacts: company || own,
    employment: company
  };
}

function find(a, ctx, userId) {
  const person = a.people.find((p) => p.id === userId);
  return person && sees(a, ctx, person) ? person : null;
}

async function roster(ctx) {
  const a = await access(ctx);
  const visible = a.people.filter((p) => sees(a, ctx, p));
  const records = await ctx.oltp.query(
    `SELECT e.user_id, e.employee_number, e.preferred_name,
            s.started_on::text AS started_on, s.ended_on::text AS ended_on,
            t.label AS type
       FROM employees e
       LEFT JOIN LATERAL (
         SELECT * FROM employments m WHERE m.user_id = e.user_id
         ORDER BY m.started_on DESC LIMIT 1
       ) s ON true
       LEFT JOIN employment_types t ON t.code = s.type_code`
  );
  const byId = new Map(records.map((r) => [r.user_id, r]));
  const places =
    a.view.name === "team" && a.view.locations
      ? a.places.filter((p) => a.view.locations.has(p.id))
      : a.places;
  return Response.json({
    view: a.view.name,
    everywhere: a.view.name !== "self" && !a.view.locations,
    me: ctx.user.id,
    places: places.map((p) => ({ id: p.id, name: p.name })),
    people: visible.map((p) => {
      const r = byId.get(p.id);
      return {
        id: p.id,
        name: r?.preferred_name || p.name,
        kind: p.kind,
        jobs: p.jobs,
        employee_number: r?.employee_number ?? null,
        type: r?.type ?? null,
        started_on: r?.started_on ?? null,
        status: statusOf(r && r.started_on ? r : null)
      };
    })
  });
}

async function employee(ctx, userId, a) {
  a = a ?? (await access(ctx));
  const person = find(a, ctx, userId);
  if (!person) return bad("no such person here", 404);
  const allowed = can(a, ctx, userId);
  const [[record], personal, contacts, spans, types, reasons] = await Promise.all([
    ctx.oltp.query(
      "SELECT employee_number, preferred_name, pronouns, work_phone FROM employees WHERE user_id = $1",
      [userId]
    ),
    allowed.personal
      ? ctx.oltp.query(
          `SELECT legal_name, birth_date::text AS birth_date, personal_email, personal_phone, address
             FROM employee_personal WHERE user_id = $1`,
          [userId]
        )
      : Promise.resolve(null),
    allowed.personal
      ? ctx.oltp.query(
          "SELECT id, name, relationship, phone FROM emergency_contacts WHERE user_id = $1 ORDER BY created_at",
          [userId]
        )
      : Promise.resolve(null),
    ctx.oltp.query(
      `SELECT m.id, m.started_on::text AS started_on, m.ended_on::text AS ended_on,
              m.type_code, t.label AS type, m.pay_basis,
              m.end_reason_code, r.label AS end_reason, m.rehire_eligible
         FROM employments m
         JOIN employment_types t ON t.code = m.type_code
         LEFT JOIN end_reasons r ON r.code = m.end_reason_code
        WHERE m.user_id = $1
        ORDER BY m.started_on DESC`,
      [userId]
    ),
    ctx.oltp.query("SELECT code, label FROM employment_types WHERE active ORDER BY label"),
    ctx.oltp.query("SELECT code, label FROM end_reasons WHERE active ORDER BY label")
  ]);
  return Response.json({
    view: a.view.name,
    can: allowed,
    person,
    record: record ?? null,
    personal: personal ? personal[0] ?? {} : null,
    contacts: contacts ?? null,
    employments: spans,
    status: statusOf(spans[0]),
    original_hire: spans.length ? spans[spans.length - 1].started_on : null,
    types,
    reasons
  });
}

const blank = (v) => (typeof v === "string" && v.trim() === "" ? null : v ?? null);

/** The person, if the caller may do `what` to them: else the refusal. */
async function allowedTo(ctx, userId, what) {
  const a = await access(ctx);
  if (!find(a, ctx, userId)) return { refused: bad("no such person here", 404) };
  if (!can(a, ctx, userId)[what]) {
    return { refused: bad(`your view (${a.view.name}) cannot change this`, 403) };
  }
  return { a };
}

async function save(ctx, userId, body) {
  const { a, refused } = await allowedTo(ctx, userId, "edit_record");
  if (refused) return refused;
  const r = body.record ?? {};
  // Someone who may not set the number keeps the one HR set.
  const number = can(a, ctx, userId).employee_number ? blank(r.employee_number) : null;
  await ctx.oltp.tx(async (tx) => {
    await tx.exec(
      `INSERT INTO employees (user_id, employee_number, preferred_name, pronouns, work_phone, updated_by)
       VALUES ($1, $2, $3, $4, $5, $6)
       ON CONFLICT (user_id) DO UPDATE SET
         employee_number = CASE WHEN $7 THEN EXCLUDED.employee_number ELSE employees.employee_number END,
         preferred_name = EXCLUDED.preferred_name,
         pronouns = EXCLUDED.pronouns,
         work_phone = EXCLUDED.work_phone,
         updated_by = EXCLUDED.updated_by,
         updated_at = now()`,
      [
        userId,
        number,
        blank(r.preferred_name),
        blank(r.pronouns),
        blank(r.work_phone),
        ctx.user.id,
        can(a, ctx, userId).employee_number
      ]
    );
    const personal = body.personal;
    if (personal) {
      await tx.exec(
        `INSERT INTO employee_personal (user_id, legal_name, birth_date, personal_email, personal_phone, address)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (user_id) DO UPDATE SET
           legal_name = EXCLUDED.legal_name, birth_date = EXCLUDED.birth_date,
           personal_email = EXCLUDED.personal_email, personal_phone = EXCLUDED.personal_phone,
           address = EXCLUDED.address, updated_at = now()`,
        [
          userId,
          blank(personal.legal_name),
          blank(personal.birth_date),
          blank(personal.personal_email),
          blank(personal.personal_phone),
          blank(personal.address)
        ]
      );
    }
  });
  return employee(ctx, userId, a);
}

/** The employee row the other records hang off, made on first write. */
async function ensureEmployee(tx, ctx, userId) {
  await tx.exec(
    "INSERT INTO employees (user_id, updated_by) VALUES ($1, $2) ON CONFLICT (user_id) DO NOTHING",
    [userId, ctx.user.id]
  );
}

async function addContact(ctx, userId, body) {
  const { a, refused } = await allowedTo(ctx, userId, "edit_contacts");
  if (refused) return refused;
  if (!blank(body.name) || !blank(body.phone)) return bad("a contact needs a name and a phone");
  await ctx.oltp.tx(async (tx) => {
    await ensureEmployee(tx, ctx, userId);
    await tx.exec(
      "INSERT INTO emergency_contacts (user_id, name, relationship, phone) VALUES ($1, $2, $3, $4)",
      [userId, body.name.trim(), blank(body.relationship), body.phone.trim()]
    );
  });
  return employee(ctx, userId, a);
}

async function removeContact(ctx, userId, contactId) {
  const { a, refused } = await allowedTo(ctx, userId, "edit_contacts");
  if (refused) return refused;
  await ctx.oltp.exec("DELETE FROM emergency_contacts WHERE id = $1 AND user_id = $2", [
    contactId,
    userId
  ]);
  return employee(ctx, userId, a);
}

/** A new span of employment: a hire, or a rehire of someone who left. */
async function startEmployment(ctx, userId, body) {
  const { a, refused } = await allowedTo(ctx, userId, "employment");
  if (refused) return refused;
  if (!blank(body.started_on) || !blank(body.type_code)) {
    return bad("a start date and an employment type are required");
  }
  const [open] = await ctx.oltp.query(
    "SELECT 1 FROM employments WHERE user_id = $1 AND (ended_on IS NULL OR ended_on >= $2)",
    [userId, body.started_on]
  );
  if (open) return bad("this person is still employed on that date; end that employment first", 409);
  await ctx.oltp.tx(async (tx) => {
    await ensureEmployee(tx, ctx, userId);
    await tx.exec(
      `INSERT INTO employments (user_id, started_on, type_code, pay_basis, created_by)
       VALUES ($1, $2, $3, $4, $5)`,
      [userId, body.started_on, body.type_code, body.pay_basis === "salaried" ? "salaried" : "hourly", ctx.user.id]
    );
  });
  return employee(ctx, userId, a);
}

/** End the open span, today or on a date ahead. */
async function endEmployment(ctx, userId, body) {
  const { a, refused } = await allowedTo(ctx, userId, "employment");
  if (refused) return refused;
  if (!blank(body.ended_on) || !blank(body.end_reason_code)) {
    return bad("an end date and a reason are required");
  }
  const rows = await ctx.oltp.query(
    `UPDATE employments SET ended_on = $2, end_reason_code = $3, rehire_eligible = $4
      WHERE user_id = $1 AND ended_on IS NULL AND started_on <= $2
      RETURNING id`,
    [userId, body.ended_on, body.end_reason_code, body.rehire_eligible !== false]
  );
  if (rows.length === 0) return bad("no open employment that starts on or before that date", 409);
  return employee(ctx, userId, a);
}

export default async (req, ctx) => {
  let body;
  try {
    body = JSON.parse(req.body || "{}");
  } catch {
    return bad("the body is not JSON");
  }
  const userId = typeof body.userId === "string" ? body.userId : null;
  switch (body.action ?? "roster") {
    case "roster":
      return roster(ctx);
    case "employee":
      return userId ? employee(ctx, userId) : bad("userId is required");
    case "save":
      return userId ? save(ctx, userId, body) : bad("userId is required");
    case "add_contact":
      return userId ? addContact(ctx, userId, body) : bad("userId is required");
    case "remove_contact":
      return userId ? removeContact(ctx, userId, body.contactId) : bad("userId is required");
    case "start_employment":
      return userId ? startEmployment(ctx, userId, body) : bad("userId is required");
    case "end_employment":
      return userId ? endEmployment(ctx, userId, body) : bad("userId is required");
    default:
      return bad(`unknown action '${body.action}'`);
  }
};
