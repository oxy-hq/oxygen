import { OxyApiError, useFunction } from "@oxy-hq/sdk";
import { useCallback, useEffect, useState } from "react";

/** Where someone works and as what, from the org's own directory (`ctx.org`). */
export interface Job {
  position: string;
  location: string | null;
  location_id: string | null;
}

export type Status = "active" | "starting" | "leaving" | "former" | "no_record";
export type View = "company" | "team" | "self";

export interface Person {
  id: string;
  name: string;
  kind: string;
  jobs: Job[];
  employee_number: string | null;
  type: string | null;
  started_on: string | null;
  status: Status;
}

export interface Roster {
  /** The caller's view, decided by the function on every call. */
  view: View;
  /** A team view that reaches every place (an org-wide position): read-only, everywhere. */
  everywhere: boolean;
  me: string;
  places: { id: string; name: string }[];
  people: Person[];
}

export interface Code {
  code: string;
  label: string;
}

export interface Employment {
  type: string;
  pay_basis: string;
  started_on: string;
  ended_on: string | null;
  end_reason: string | null;
  rehire_eligible: boolean | null;
}

export interface Contact {
  id: string;
  name: string;
  relationship: string | null;
  phone: string | null;
}

export interface EmployeeRecord {
  employee_number?: string | null;
  preferred_name?: string | null;
  pronouns?: string | null;
  work_phone?: string | null;
}

export interface Personal {
  legal_name?: string | null;
  birth_date?: string | null;
  personal_email?: string | null;
  personal_phone?: string | null;
  address?: string | null;
}

/** What the caller may change on this person. The function refuses the rest either way. */
export interface Can {
  edit_record: boolean;
  employee_number: boolean;
  personal: boolean;
  edit_contacts: boolean;
  employment: boolean;
}

export interface Employee {
  can: Can;
  person: Omit<Person, "status" | "employee_number" | "type" | "started_on">;
  record: EmployeeRecord | null;
  /** Null when the caller may not see it (a manager): HR and the person only. */
  personal: Personal | null;
  contacts: Contact[] | null;
  employments: Employment[];
  status: Status;
  original_hire: string | null;
  types: Code[];
  reasons: Code[];
}

/** Oxy has not set up this org's store yet: the app says so instead of failing. */
export function isNotReady(error: unknown): boolean {
  return (
    error instanceof OxyApiError &&
    (error.code === "install_not_ready" || error.message.includes("install_not_ready"))
  );
}

/** The one function's answer, or the error it gave in its body. */
function unwrap<T>(value: unknown): T {
  if (value && typeof value === "object" && "error" in value && typeof value.error === "string") {
    throw new Error(value.error);
  }
  return value as T;
}

export interface Read<T> {
  data: T | null;
  error: Error | null;
  loading: boolean;
  reload: () => void;
  /** Takes a newer answer in place (a change answers with the whole record). */
  setData: (data: T) => void;
}

/** Reads `action` (and its arguments) on mount and whenever `key` changes. */
function useRead<T>(body: Record<string, unknown> | null, key: string): Read<T> {
  const fn = useFunction("people");
  const [state, setState] = useState<{ data: T | null; error: Error | null; loading: boolean }>({
    data: null,
    error: null,
    loading: true
  });
  const [tick, setTick] = useState(0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `key` stands for `body`; `tick` re-reads.
  useEffect(() => {
    if (!body) return;
    let live = true;
    setState((s) => ({ ...s, loading: true, error: null }));
    fn.invoke(body)
      .then((value) => live && setState({ data: unwrap<T>(value), error: null, loading: false }))
      .catch((error: Error) => live && setState({ data: null, error, loading: false }));
    return () => {
      live = false;
    };
  }, [key, tick]);
  const reload = useCallback(() => setTick((t) => t + 1), []);
  const setData = useCallback(
    (data: T) => setState({ data, error: null, loading: false }),
    []
  );
  return { ...state, reload, setData };
}

export function useRoster(): Read<Roster> {
  return useRead<Roster>({ action: "roster" }, "roster");
}

export function useEmployee(userId: string | null): Read<Employee> {
  return useRead<Employee>(userId ? { action: "employee", userId } : null, userId ?? "");
}

/** A change to one person: answers with their whole record, as `employee` does. */
export function useChange(userId: string) {
  const fn = useFunction("people");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const run = useCallback(
    async (what: string, body: Record<string, unknown>): Promise<Employee | null> => {
      setBusy(what);
      setError(null);
      try {
        return unwrap<Employee>(await fn.invoke({ userId, ...body }));
      } catch (e) {
        setError(e instanceof Error ? e.message : String(e));
        return null;
      } finally {
        setBusy(null);
      }
    },
    [fn, userId]
  );
  return { run, busy, error, clearError: () => setError(null) };
}
