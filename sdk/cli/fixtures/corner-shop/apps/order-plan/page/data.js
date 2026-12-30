const app = window.__OXY_APP__;

export async function ask(question) {
  const response = await fetch(`${app.apiBaseUrl}/api/projects/${app.projectId}/semantic-query`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(question)
  });
  const answer = await response.json();
  if (!response.ok) throw new Error(answer.message ?? `the question failed (${response.status})`);
  return answer.rows.map((row) =>
    Object.fromEntries(answer.columns.map((column, at) => [column.split("__").at(-1), row[at]]))
  );
}

/** A function answers as an event stream: `data` holds what it returned, `done` its status. */
export async function call(name, body) {
  const response = await fetch(`${app.basePath}fn/${name}`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body ?? {})
  });
  const events = Object.fromEntries(
    (await response.text())
      .split("\n\n")
      .filter(Boolean)
      .map((frame) => {
        const [event, data] = frame.split("\n");
        return [event.slice(7), JSON.parse(data.slice(6))];
      })
  );
  if (events.error) throw new Error(events.error.message);
  if (events.done.status >= 300) throw new Error(events.data?.message ?? "it was not saved");
  return events.data;
}
