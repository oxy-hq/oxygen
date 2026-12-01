import type * as React from "react";
import { EmptyState, LoadError, SkeletonRows } from "@oxy-hq/sdk/ui";
import { isNotReady, useRoster } from "./api";
import { Directory } from "./Directory";
import { UsersThreeIcon } from "./icons";
import { PersonRecord } from "./Record";

/**
 * People. The function decides who sees what on every call; the page draws the answer.
 * HR and a manager get the directory (everyone, or their places); everyone else gets
 * their own record, as a page of its own.
 */
export function App() {
  const roster = useRoster();

  if (roster.loading && !roster.data) {
    return (
      <Page>
        <SkeletonRows rows={8} cols={4} />
      </Page>
    );
  }
  if (roster.error) {
    if (isNotReady(roster.error)) {
      return (
        <Page>
          <EmptyState
            icon={<UsersThreeIcon />}
            title='People is being set up'
            className='people-setup'
          >
            Oxy is getting your organization's records ready. Check back soon: nothing for you to
            do.
          </EmptyState>
        </Page>
      );
    }
    return (
      <Page>
        <LoadError title="Couldn't load people" onRetry={roster.reload}>
          {roster.error.message}
        </LoadError>
      </Page>
    );
  }
  const data = roster.data;
  if (!data) return null;
  if (data.view === "self") {
    return (
      <Page narrow>
        <header className='people-head'>
          <h1 className='people-title'>Your record</h1>
          <p className='people-lead'>What your employer keeps about you. You can change your own details.</p>
        </header>
        <PersonRecord userId={data.me} me={data.me} onChanged={roster.reload} />
      </Page>
    );
  }
  return (
    <Page>
      <Directory roster={data} onChanged={roster.reload} />
    </Page>
  );
}

function Page({ narrow, children }: { narrow?: boolean; children: React.ReactNode }) {
  return <main className={narrow ? "people-page people-page--narrow" : "people-page"}>{children}</main>;
}
