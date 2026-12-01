// People — the page. No build step, no dependencies.
//
// Every call goes to the app's one function, `people`, the way the SDK's
// `useFunction` does: a POST to `<apiBase>/customer-apps/<org>/<app>/fn/people`,
// answered as server-sent events. The org and slug come from the
// `window.__OXY_APP__` Oxy stamps into the page, so the same bundle works in
// every org that installs it. Results are data: rendered with textContent.

const app = window.__OXY_APP__ || {};
const $ = (id) => document.getElementById(id);

const STATUS = {
  active: "Active",
  starting: "Starting",
  leaving: "Leaving",
  former: "Former",
  no_record: "No record"
};

function el(tag, attrs = {}, ...children) {
  const node = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v == null || v === false) continue;
    if (k === "class") node.className = v;
    else if (k.startsWith("on")) node.addEventListener(k.slice(2), v);
    else node.setAttribute(k, v === true ? "" : v);
  }
  for (const child of children.flat()) {
    if (child == null || child === false) continue;
    node.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return node;
}

function readFrames(raw) {
  const out = { value: null, status: 200, error: null };
  for (const frame of raw.split("\n\n")) {
    let event = "message";
    let data = "";
    for (const line of frame.split("\n")) {
      if (line.startsWith("event:")) event = line.slice(6).trim();
      else if (line.startsWith("data:")) data += line.slice(5).trim();
    }
    if (!data) continue;
    if (event === "data") out.value = JSON.parse(data);
    if (event === "done") out.status = JSON.parse(data).status ?? 200;
    if (event === "error") out.error = JSON.parse(data).message || "the call failed";
  }
  return out;
}

/** The org's store for this app is not provisioned yet: Oxy is setting it up. */
class NotReady extends Error {
  constructor() {
    super("People is still being set up for your organization.");
  }
}

async function call(body) {
  const org = encodeURIComponent(app.orgSlug || "");
  const slug = encodeURIComponent(app.slug || "");
  const response = await fetch(`${app.apiBaseUrl || ""}/customer-apps/${org}/${slug}/fn/people`, {
    method: "POST",
    headers: { "content-type": "application/json", accept: "text/event-stream" },
    body: JSON.stringify(body)
  });
  const raw = await response.text();
  if (response.status === 503 && raw.includes("install_not_ready")) throw new NotReady();
  if (!response.ok) throw new Error(raw.trim() || `HTTP ${response.status}`);
  const out = readFrames(raw);
  if (out.error) throw new Error(out.error);
  if (out.value && out.value.error) throw new Error(out.value.error);
  return out.value;
}


// ── Views ───────────────────────────────────────────────────────────────────
//
// The function decides the caller's view (`company`, `team` or `self`) and
// what they may change (`can`); the page only draws what it is told. Hiding a
// button is not the check: the function refuses the call either way.

const state = { view: null, everywhere: false, me: null, people: [], places: [], selected: null };

const VIEW_LABEL = {
  company: () => "Company · everyone",
  team: () => (state.everywhere ? "Every location · read-only" : `My team · ${state.places.map((p) => p.name).join(", ")}`),
  self: () => "My profile"
};

function jobLine(person) {
  if (!person.jobs.length) return el("span", { class: "sub" }, "No position");
  return person.jobs.map((job) =>
    el("div", {}, job.position, job.location ? el("span", { class: "sub" }, ` · ${job.location}`) : null)
  );
}

function stat(label, value) {
  return el("div", { class: "stat" }, el("div", { class: "value" }, String(value)), el("div", { class: "label" }, label));
}

function renderStats() {
  const count = (status) => state.people.filter((p) => p.status === status).length;
  const stats = [stat("People", state.people.length), stat("Active", count("active"))];
  if (state.view === "company") {
    stats.push(stat("Leaving", count("leaving")), stat("No record", count("no_record")), stat("Locations", state.places.length));
  }
  $("stats").replaceChildren(...stats);
}

function renderRoster() {
  const q = $("search").value.trim().toLowerCase();
  const place = $("place").value;
  const shown = state.people.filter(
    (p) =>
      (!q || p.name.toLowerCase().includes(q) || (p.employee_number || "").toLowerCase().includes(q)) &&
      (!place || p.jobs.some((j) => j.location_id === place))
  );
  $("counts").textContent = `${shown.length} shown`;
  $("rows").replaceChildren(
    ...(shown.length
      ? shown.map((p) =>
          el(
            "tr",
            { class: p.id === state.selected ? "on" : null, onclick: () => open(p.id) },
            el(
              "td",
              {},
              p.name,
              p.id === state.me ? el("span", { class: "you" }, "you") : null,
              el("div", { class: "sub" }, p.employee_number ? `#${p.employee_number}` : p.kind)
            ),
            el("td", {}, jobLine(p)),
            el("td", {}, el("span", { class: `chip ${p.status}` }, STATUS[p.status])),
            el("td", {}, p.type ?? "—"),
            el("td", {}, p.started_on ?? "—")
          )
        )
      : [el("tr", {}, el("td", { colspan: 5, class: "state" }, "Nobody matches."))])
  );
}

async function load() {
  try {
    const data = await call({ action: "roster" });
    state.view = data.view;
    state.everywhere = data.everywhere;
    state.me = data.me;
    state.places = data.places;
    state.people = data.people.sort((a, b) => a.name.localeCompare(b.name));
    $("org").textContent = app.orgSlug || "";
    $("view").textContent = VIEW_LABEL[state.view]();
    $("view").className = `view ${state.view}`;
    document.body.dataset.view = state.view;
    if (state.view === "self") {
      if (state.selected !== state.me) open(state.me);
      return;
    }
    $("place").replaceChildren(
      el("option", { value: "" }, state.view === "team" && !state.everywhere ? "All my locations" : "All locations"),
      ...state.places.map((p) => el("option", { value: p.id }, p.name))
    );
    renderStats();
    renderRoster();
  } catch (e) {
    if (e instanceof NotReady) return settingUp();
    $("rows").replaceChildren(el("tr", {}, el("td", { colspan: 5, class: "state error" }, e.message)));
  }
}

/** Shown until Oxy has set up the org's store: no roster, no tools, one note. */
function settingUp() {
  document.body.dataset.view = "setup";
  $("org").textContent = app.orgSlug || "";
  $("detail").replaceChildren(
    el(
      "section",
      { class: "setup" },
      el("h2", {}, "Being set up"),
      el("p", { class: "note" }, "People is still being set up for your organization. Check back soon.")
    )
  );
}

// ── One person ──────────────────────────────────────────────────────────────

function field(label, name, value, opts = {}) {
  return el(
    "label",
    { class: opts.wide ? "wide" : null },
    label,
    el("input", { name, value: value ?? "", type: opts.type || "text", disabled: opts.disabled })
  );
}

function select(label, name, options, value) {
  return el(
    "label",
    {},
    label,
    el("select", { name }, ...options.map((o) => el("option", { value: o.code, selected: o.code === value }, o.label)))
  );
}

function values(form) {
  return Object.fromEntries(new FormData(form).entries());
}

async function act(body, flash) {
  try {
    const data = await call({ userId: state.selected, ...body });
    renderPerson(data);
    if (flash) $("detail").querySelector("header").append(el("span", { class: "flash" }, "Saved"));
    load();
  } catch (e) {
    alert(e.message);
  }
}

function recordSection(d) {
  const record = d.record ?? {};
  const locked = !d.can.edit_record;
  return el(
    "section",
    {},
    el("h3", {}, "Record"),
    el(
      "div",
      { class: "grid" },
      field("Employee #", "employee_number", record.employee_number, { disabled: !d.can.employee_number }),
      field("Preferred name", "preferred_name", record.preferred_name, { disabled: locked }),
      field("Pronouns", "pronouns", record.pronouns, { disabled: locked }),
      field("Work phone", "work_phone", record.work_phone, { disabled: locked })
    )
  );
}

function personalSection(d) {
  if (!d.can.personal) {
    return el("section", {}, el("p", { class: "note" }, "Personal details and emergency contacts are for HR and the person themselves."));
  }
  const p = d.personal ?? {};
  return el(
    "section",
    {},
    el("h3", {}, "Personal"),
    el(
      "div",
      { class: "grid" },
      field("Legal name", "legal_name", p.legal_name, { wide: true }),
      field("Birth date", "birth_date", p.birth_date, { type: "date" }),
      field("Personal phone", "personal_phone", p.personal_phone),
      field("Personal email", "personal_email", p.personal_email, { wide: true }),
      field("Address", "address", p.address, { wide: true })
    )
  );
}

function profileForm(d) {
  return el(
    "form",
    {
      onsubmit: (e) => {
        e.preventDefault();
        const v = values(e.target);
        act(
          {
            action: "save",
            record: {
              employee_number: v.employee_number,
              preferred_name: v.preferred_name,
              pronouns: v.pronouns,
              work_phone: v.work_phone
            },
            personal: d.can.personal
              ? {
                  legal_name: v.legal_name,
                  birth_date: v.birth_date,
                  personal_email: v.personal_email,
                  personal_phone: v.personal_phone,
                  address: v.address
                }
              : undefined
          },
          true
        );
      }
    },
    recordSection(d),
    personalSection(d),
    d.can.edit_record
      ? el("div", { class: "actions pad" }, el("button", { class: "primary", type: "submit" }, "Save"))
      : el("p", { class: "note pad" }, "Read-only: HR and the person themselves change this record.")
  );
}

function contactsSection(d) {
  if (!d.contacts) return null;
  return el(
    "section",
    {},
    el("h3", {}, "Emergency contacts"),
    ...d.contacts.map((c) =>
      el(
        "div",
        { class: "row" },
        el("div", {}, c.name, el("div", { class: "sub" }, [c.relationship, c.phone].filter(Boolean).join(" · "))),
        d.can.edit_contacts
          ? el("button", { class: "link", type: "button", onclick: () => act({ action: "remove_contact", contactId: c.id }) }, "Remove")
          : null
      )
    ),
    d.contacts.length ? null : el("p", { class: "note" }, "None yet."),
    d.can.edit_contacts
      ? el(
          "form",
          {
            onsubmit: (e) => {
              e.preventDefault();
              act({ action: "add_contact", ...values(e.target) });
            }
          },
          el("div", { class: "grid" }, field("Name", "name", ""), field("Relationship", "relationship", ""), field("Phone", "phone", "", { wide: true })),
          el("div", { class: "actions" }, el("button", { type: "submit" }, "Add contact"))
        )
      : null
  );
}

function employmentForm(d) {
  if (!d.can.employment) return null;
  const open = d.employments.find((m) => !m.ended_on);
  const todayIso = new Date().toISOString().slice(0, 10);
  if (open) {
    return el(
      "form",
      {
        onsubmit: (e) => {
          e.preventDefault();
          const v = values(e.target);
          act({ action: "end_employment", ...v, rehire_eligible: v.rehire_eligible === "yes" });
        }
      },
      el(
        "div",
        { class: "grid" },
        field("Last day", "ended_on", todayIso, { type: "date" }),
        select("Reason", "end_reason_code", d.reasons, "resigned"),
        select("Rehire", "rehire_eligible", [{ code: "yes", label: "Eligible" }, { code: "no", label: "Not eligible" }], "yes")
      ),
      el("div", { class: "actions" }, el("button", { type: "submit" }, "End employment"))
    );
  }
  return el(
    "form",
    {
      onsubmit: (e) => {
        e.preventDefault();
        act({ action: "start_employment", ...values(e.target) });
      }
    },
    el(
      "div",
      { class: "grid" },
      field("Start date", "started_on", todayIso, { type: "date" }),
      select("Type", "type_code", d.types, "part_time"),
      select("Pay", "pay_basis", [{ code: "hourly", label: "Hourly" }, { code: "salaried", label: "Salaried" }], "hourly")
    ),
    el("div", { class: "actions" }, el("button", { class: "primary", type: "submit" }, d.employments.length ? "Rehire" : "Start employment"))
  );
}

function employmentSection(d) {
  return el(
    "section",
    {},
    el("h3", {}, "Employment"),
    d.original_hire ? el("p", { class: "note" }, `Originally hired ${d.original_hire}`) : null,
    ...d.employments.map((m) =>
      el(
        "div",
        { class: "row" },
        el(
          "div",
          {},
          `${m.type} · ${m.pay_basis}`,
          el(
            "div",
            { class: "sub" },
            `${m.started_on} → ${m.ended_on ?? "now"}`,
            m.end_reason ? ` · ${m.end_reason}${m.rehire_eligible === false ? " · not eligible for rehire" : ""}` : ""
          )
        )
      )
    ),
    d.employments.length ? null : el("p", { class: "note" }, "No employment recorded."),
    employmentForm(d)
  );
}

function renderPerson(d) {
  const p = d.person;
  const record = d.record ?? {};
  $("detail").replaceChildren(
    el(
      "header",
      {},
      el("h2", {}, record.preferred_name || p.name, p.id === state.me ? el("span", { class: "you" }, "you") : null),
      el("div", { class: "sub" }, p.jobs.map((j) => (j.location ? `${j.position} · ${j.location}` : j.position)).join(", ") || "No position"),
      el("div", {}, el("span", { class: `chip ${d.status}` }, STATUS[d.status]))
    ),
    ...[profileForm(d), contactsSection(d), employmentSection(d)].filter(Boolean)
  );
}

async function open(userId) {
  state.selected = userId;
  if (state.view !== "self") renderRoster();
  $("detail").replaceChildren(el("p", { class: "state" }, "Loading…"));
  try {
    renderPerson(await call({ action: "employee", userId }));
  } catch (e) {
    $("detail").replaceChildren(el("p", { class: "state error" }, e.message));
  }
}

$("search").addEventListener("input", renderRoster);
$("place").addEventListener("change", renderRoster);
load();
