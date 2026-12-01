# People — a catalog app

Employee records for any org that installs it: the worked example of a catalog app
(`internal-docs/catalog-apps.md`), built once in its publisher's org and installed into
many.

## Who sees what

The function decides the caller's view on every call; the page only draws it.

| View | Who | Sees | Changes |
| --- | --- | --- | --- |
| Company | the app's admins (an org's owner is one): HR | everyone, with headcount | everything: records, employee numbers, starting and ending employment |
| Team | an org member assigned to places, or holding an org-wide position (an area manager, corporate), which reaches every place | the people at their places: jobs, status, record | their own record only |
| Self | everyone else (crew, a member with no position) | their own record | their own name, pronouns, phone, personal details, emergency contacts |

Personal details and emergency contacts are the person's and HR's only: a manager never
sees a home address or a relative's phone, however many places they reach. HR is whoever
the org makes an admin of the app; no position makes someone HR. `ctx.user.reach` is the ceiling and the app
only tightens it: the platform lets an org member with no position reach every place,
and here they see themselves.

## What it keeps, and where

The org's people, locations, positions and who works where belong to the platform. Settings
manages them, and the app reads them through `ctx.org` (`"org": { "read": true }`). The
app keeps only what the platform does not, in the installing org's own database, under the
store named after the catalog app's id (`app_cat__<id>`):

| Table | Holds |
| --- | --- |
| `employees` | the employee record, keyed by the platform's user id: number, preferred name, pronouns, work phone |
| `employee_personal` | legal name, birth date, personal contact and address: HR and the person only |
| `emergency_contacts` | who to call: HR and the person only |
| `employments` | spans of employment. A rehire is a new row; status comes from the dates |
| `employment_types`, `end_reasons` | the words an org may use, each with a fixed `code` |

The tables are the same in every org (`migrations/`). Installing applies them to the org's
store; each release of the app applies new ones to every install.

## Ship it

No build step: the bundle is this directory. CI publishes it when it changes on `main`
(`.github/workflows/catalog-apps.yaml`); by hand, from here:

```sh
oxyc oltp provision --org <publisher-org> --writer app:people   # its own store, once
oxyc publish --dir . --prebuilt --org <publisher-org> --app people
oxyc promote <publisher-org>/people                             # every install migrates
```

Installing is Oxy's, from the admin console's **Catalog** page: list the app, then turn on
**Default** (every org gets it) or install it into one org. An install starts as *needs
store*; the page's **Provision** button (or `oxyc oltp provision --org <org> --writer
app:cat__<catalog app id without dashes>`) makes the org's store, and its tables follow at
once. Until then People shows "Being set up".
