//! `oxy-authz` — Oxy's **authorization** decision layer: one place that states who may
//! do what, so the answer is not re-derived at ~170 call sites. Authentication (who you
//! are) lives in `oxy-authn`; this is authorization (what you may do).
//!
//! Design & rejected-engines rationale: this crate's `CLAUDE.md` (the original
//! unification design doc was distilled there; its history is in git).
//!
//! ## The model
//!
//! An [`Action`] is the closed vocabulary Oxy owns. Each maps to the authority `Ring`
//! that may perform it, and [`allows`] is the single `match` that states every ring.
//! Callers supply only FACTS — [`PrincipalFacts`], which orgs the principal
//! owns/admins/manages and the two global flags — plus a [`Resource`]. Loading those
//! facts is NOT here: it reaches app-specific primitives (org membership, partner
//! scope, the global-admin table), so it lives in `oxy-app`. This crate stays
//! transport-agnostic: it returns a bool or a [`Denied`], never an HTTP status.
//!
//! ## Why there is no policy engine
//!
//! This was built on Cedar and the engine was removed, because it earned nothing here:
//!
//! * The policy was generated from [`Action`] by string concatenation and parsed at
//!   runtime, so the one declarative, readable policy it was adopted for never existed
//!   as an artifact — what a reviewer read was Rust assembling policy text.
//! * The entity graph was degenerate. Every [`Resource`] carries its `org_id`, so the
//!   hierarchy only rediscovered what the caller had already supplied; every rule
//!   reduced to set containment, which is what [`allows`] does directly.
//! * `cedar validate` could not see the bug class this model actually hit: with every
//!   set typed `Set<Org>`, wiring the wrong capability into a ring type-checked clean.
//!   Verified — swapping `manage_apps_orgs` for `develop_apps_orgs` passed validation
//!   and was caught only by the behavioural tests.
//! * Policy-as-data (external authors, per-tenant roles) is an explicit non-goal
//!   (design §2) — and that is the requirement that pays for an engine.
//!
//! The value was never the engine: it was stating the model explicitly and DIFFERENCING
//! it against the shipped checks. That found every real bug here (billing excluded the
//! override; `develop_apps` is not `manage_apps`; operator reach must not out-rank a
//! real membership). Those tests survive; the runtime did not. Adopt an engine when
//! policy must be authored as data — not to compute `contains`.
//!
//! Fails **closed**: an unmapped combination simply has no arm that grants.

// A duplicate match arm in `allows` would silently shadow a later ring, so the
// exhaustiveness guarantee this crate rests on gets a hard lint rather than the
// default warning. Verified clean at the time of adding.
#![deny(unreachable_patterns)]

use uuid::Uuid;

mod app_access;
mod app_check;
pub mod factory;
pub mod kiosk_device;
pub mod port;
mod principal;
mod sandbox_agent;
mod token;
pub mod token_source;
pub use app_access::{AppActionGrant, AppReach};
pub use kiosk_device::KioskDeviceReach;
pub use port::*;
pub use principal::*;
pub use sandbox_agent::{EnvFacet, SandboxAgent, SandboxAgentReach, SandboxApp};
pub use token::{RoleCeiling, TokenGrant, TokenReach};

#[cfg(test)]
mod app_checker_tests;
#[cfg(test)]
mod compile_check_tests;
#[cfg(test)]
mod delegation_tests;
#[cfg(test)]
mod promote_override_tests;
#[cfg(test)]
mod service_account_tests;

/// An action a principal may take on a resource. Oxy owns this closed vocabulary, and
/// [`allows`] must have an arm for every variant — adding one here without giving it a
/// `Ring` fails the build, which is the exhaustiveness guarantee this enum exists for.
/// Grow it as families migrate.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Action {
    /// Read anything in an org — any member.
    OrgRead,
    /// Invite / set-role / remove a member — org owner/admin, a managing partner,
    /// or global admin/owner.
    MemberInvite,
    MemberSetRole,
    MemberRemove,
    /// Create / rename / retire a LOCATION, and define the org's own roles —
    /// org owner/admin, a managing partner, or a global operator. Same ring as
    /// member management because it is the same authority: deciding the shape
    /// of the org rather than doing work inside it.
    ///
    /// Note what this is NOT. A tenant-defined role is a label and a routing
    /// target, never an authorization principal — `org_roles` grants nothing on
    /// its own. Giving it a ring of its own would invite exactly the
    /// conflation this comment exists to prevent.
    ManageLocations,
    ManageOrgRoles,
    /// Create, edit, publish, re-file or trash a DOCUMENT or folder, and decide
    /// its visibility — org owner/admin, a managing partner, or a global
    /// operator. Same ring as member and location management, and for the same
    /// reason: deciding what the org publishes to itself is deciding the shape
    /// of the org, not doing work inside it.
    ///
    /// Note the asymmetry with reading, which is the whole design. This action
    /// gates WRITES only. Who may READ a document is a query filter — a
    /// frontline worker holds no `org_members` row by design and the readable
    /// set is unbounded per user, so a ring would need an unbounded fact on the
    /// hot path. `visible_documents()` owns that; this owns nothing about it.
    ///
    /// Deliberately NOT open to a plain member in v1. Broadening authorship is
    /// a later policy knob and a safe one — the model can only subtract, so
    /// widening later cannot open a hole, while pre-widening now could.
    ManageDocuments,
    /// Put a person in a position at a place, or take them out of one —
    /// `org_role_members`. Same ring again: an assignment decides the shape of
    /// the org's roster, and a store manager holding a position is not thereby
    /// able to hand one to somebody else. Note the grantee side is NOT decided
    /// here — an assignment names a member or an active frontline worker, and
    /// the writer checks that standing the way the app access settings do.
    ManageAssignments,
    /// List, create, re-link, rename or revoke the org's KIOSK DEVICES — the
    /// tablets a frontline PIN is only usable on (`frontline_devices.rs`). Org
    /// owner/admin, a managing partner, or a global operator: the same ring as
    /// member management, which is what the routes asked for when they rode
    /// `OrgAdmin`'s representative `MemberSetRole`.
    ///
    /// Named so a credential can be narrowed to it. An app approved to manage
    /// kiosks (`app_access`) holds this action and nothing else of the ring;
    /// riding `MemberSetRole`, it would have held role changes too.
    FrontlineDeviceManage,
    /// A bound frontline DEVICE — a store till — calls a custom app's function
    /// route with its own short-lived device token, nobody signed in
    /// ([`kiosk_device`]). Held by **no person, token or staff standing**: its
    /// ring admits nobody through [`PrincipalFacts`]. The one principal that
    /// holds it is a device, through [`kiosk_device::KioskDeviceReach::allows`],
    /// and only on an app of its own org that an org admin granted it.
    ///
    /// Its own action rather than [`Self::AppAccess`]: opening an app is a
    /// person's act and every person shape reaches it some way, while this is
    /// one device's act on one granted app, and a device covers nothing else.
    KioskDeviceCall,
    /// Create, edit, disable or delete an org's SERVICE ACCOUNTS, and mint,
    /// extend, regenerate or revoke their tokens — org owner/admin, a managing
    /// partner, or a global operator. Same ring as member management, and for
    /// the same reason: a service account is a principal the org adds to
    /// itself, with a standing the admin chooses.
    ///
    /// Not open to a plain member: a member could otherwise mint themselves an
    /// admin-standing machine. And never reachable with a token at all — the
    /// routes are session-only — so a service account cannot manage service
    /// accounts whatever its standing.
    ServiceAccountManage,
    /// See every API token that reaches the org (the org token inventory) and
    /// what each did there — the same ring. A token is a way into the org, so
    /// the list of them is the org's officers' to read, not every member's.
    TokenInventoryView,
    /// End one personal token's reach into the org without touching what it
    /// reaches elsewhere — the same ring. The org decides what may reach it;
    /// the token's owner is told, and keeps the token.
    TokenGrantRevoke,
    /// Read or set the org's token policy: a lifetime cap, whether all-access
    /// tokens reach the org, and whether trust policies must name an
    /// environment — the same ring. It decides which credentials may act in
    /// the org, so it is the officers', not every member's; setting it is
    /// session-only besides, so no token can loosen the policy over itself.
    TokenPolicyManage,
    /// Billing (Stripe portal / invoices / checkout) — a **real** org owner or
    /// admin. Mirrors the `OrgAdminStrict` guard: unlike member management, the
    /// cross-tenant global-operator override does NOT reach it (Oxy staff are
    /// deliberately barred from a tenant's billing), and neither does a partner.
    OrgBilling,
    /// Owner-exclusive org operations (delete, ownership transfer, owner-promotion)
    /// — the `OrgOwner` guard: a real org **owner**, or a global operator acting in
    /// via the synthetic-Owner override. A partner (assumes only Admin) cannot.
    OrgOwnerManage,
    /// A **real** member's read (billing-status banner, checkout verify) — the
    /// `OrgMemberStrict` guard: any real org member, but NOT the cross-tenant
    /// override (so a tenant's billing state never leaks to an operator).
    OrgReadStrict,
    /// Destructive / settings-changing workspace action (delete, settings,
    /// force-push) — the `WorkspaceAdmin` guard: effective workspace Owner/Admin.
    /// Org owner/admin reach it through the org→workspace hierarchy; a per-workspace
    /// override can elevate a plain member; a managing partner (assumes Admin) and a
    /// global operator reach it via the override path.
    WorkspaceManage,
    /// Edit workspace contents (commit / push / pull / file edit) — the
    /// `WorkspaceEditor` guard: anyone above Viewer. Every org member resolves to at
    /// least workspace Member (overrides only elevate), so this is effectively any
    /// member of the workspace's org, plus a managing partner or global operator.
    WorkspaceEdit,
    /// Upload a source report into the workspace's landing zone
    /// (`POST /{workspace_id}/source-uploads/reports`) — the `WorkspaceEditor`
    /// reach, as that route has always had: writing a pipeline's input is a
    /// contributor act. A new id rather than `WorkspaceEdit` so an app approved
    /// to upload reports (`app_access`) holds this and not every workspace edit.
    SourceUploadReport,
    /// Price an experiment design against a workspace's own history
    /// (`POST /experiments/{name}/price`): inserts a proposal row, enqueues a
    /// warehouse-reading job and appends to the pre-registration proposal log.
    /// The `WorkspaceEditor` reach — any member above Viewer — because pricing
    /// is a contributor act: it costs queries, it edits no workspace file and
    /// moves no lever. A managing partner and a global operator reach it through
    /// the same override path as [`Self::WorkspaceEdit`]; a Viewer does not (the
    /// shipped guard's `role > Viewer` term subtracts them).
    ExperimentPrice,
    /// Create an experiment, write a new version of its design, or adopt a
    /// priced proposal as one (`POST /experiments`, `POST …/designs`,
    /// `POST …/proposals/{id}/use`). Insert-only records, no lever moved — the
    /// same contributor act as pricing, so the same ring.
    ExperimentAuthor,
    /// Register one design version as the experiment's run
    /// (`POST /experiments/{name}/register`). Commits the workspace to flipping
    /// the lever on schedule, so it is gated like aborting one — `WorkspaceAdmin`.
    /// A retrospective run (`POST /experiments/{name}/retrospective`) moves no
    /// lever but takes the experiment's only run for good, so it shares the ring.
    ExperimentRegister,
    /// Apply an experiment's proposed driver coefficient as a **branch** of the
    /// workspace's repo — the `ExperimentWriteBackApplier` guard. Deliberately the
    /// same ring as [`Self::WorkspaceEdit`]: it writes and commits one workspace
    /// file on a new branch, which is what editing workspace contents means. It
    /// never reaches `main` (the handler enforces that), so it needs no more than
    /// an editor. A new id rather than reusing `WorkspaceEdit` so the `authz` log
    /// says what was attempted and a future tightening touches one arm.
    ExperimentApplyWriteBack,
    /// Abort a registered or live experiment run (`POST /experiments/{name}/abort`).
    /// The abort turns the lever's `off` automation on at every treated unit, so it
    /// is gated like running a stored automation by hand — schedule Run-now,
    /// `WorkspaceAdmin`: an effective workspace Owner/Admin, a managing partner, or
    /// staff with `ManageOrgSettings`. Deliberately NOT any member: a plain member
    /// may read the run but cannot end a pre-registered experiment.
    ExperimentAbort,
    /// Open a custom app, **by app id** (`user_can_access_app` — every surface that
    /// has the `apps` row in hand): a real member of the app's org, an Oxy global
    /// admin, or a partner operator whose ceiling grants `develop_apps`.
    /// Deliberately NOT the general "manage" partner path — develop_apps is the
    /// read-the-app's-data capability, distinct from manage_apps.
    ///
    /// When the app is **restricted** (`apps.visibility = 'members'`), plain org
    /// membership no longer suffices — the principal must hold an `app_members`
    /// row, or be an org officer (owner/admin) / staff / a develop_apps partner.
    /// That is the one place in this model where a fact SUBTRACTS reach rather
    /// than adding it.
    ///
    /// The workspace-keyed data plane behind an app is [`Self::WorkspaceDataAccess`],
    /// a different resource: do not hand this ring a workspace id.
    AppAccess,
    /// Another app's `ctx.apps.call` or `ctx.apps.send`, from a run that has a
    /// person behind it: may that person open the target app? It decides what
    /// [`Self::AppAccess`] decides — the same ring — and is its own action so
    /// the log says a call was attempted and a later tightening touches one arm
    /// (the precedent is [`Self::ExperimentApplyWriteBack`] on the
    /// `WorkspaceEdit` ring). A background run (a schedule, an event) has no
    /// person and is not asked. A sandbox agent token does not cover it.
    AppCall,
    /// Reach a workspace's custom-app **data plane** (`check_custom_app_gates`):
    /// every route under `/customer-apps/{workspace}/…` — SQL and semantic queries,
    /// agent asks, automation runs, threads, activity. Keyed on a WORKSPACE, not an
    /// app, because what it serves is workspace data shared by every app published
    /// from that workspace; there is no app id on the wire to restrict by.
    ///
    /// Same reach as [`Self::AppAccess`] on an unrestricted app — an org member,
    /// Oxy staff with `develop_apps`, a `develop_apps` partner — plus a **frontline
    /// worker** holding a grant on ANY app published from this workspace. That last
    /// term is why this is its own action rather than `AppAccess` with a workspace
    /// id: the frontline grant is per app, and a ring asked about a workspace could
    /// never find it. (It was asked exactly that for a while, and the gate grew an
    /// exemption that skipped the model for workers. This is the model's answer.)
    WorkspaceDataAccess,
    /// Administer a custom app from *inside* the app — its privileged surface
    /// (e.g. the warehouse app's `?view=admin` and the data behind it). Any org
    /// **officer** (owner or admin), an `app_members` row with `role = 'admin'`,
    /// or Oxy staff.
    ///
    /// The `app_members` admin role extends admin rights DOWNWARD: it names an
    /// app's administrator who is NOT an org officer (the warehouse admin who
    /// isn't org staff), without granting org-wide billing/member management.
    /// Deliberately not a develop_apps partner — building an app is not
    /// administering its live privileged surface.
    AppAdmin,
    /// Decide WHO may open a custom app: flip `apps.visibility`, and grant or
    /// revoke `app_members` / `app_team_grants` rows. Also covers the org's team
    /// roster (`org_teams`, `org_team_members`), which exists only to be granted.
    ///
    /// An org **officer** (owner or admin), Oxy staff, or a partner whose ceiling
    /// grants `manage_apps`. Naming an app's audience is app LIFECYCLE — the same
    /// thing `manage_apps` already means — which is why the partner term belongs
    /// here and pointedly not on [`Action::AppAdmin`].
    ///
    /// Separate from [`Action::AppAdmin`] on purpose: administering an app's
    /// privileged surface (what an app admin does) is not the same authority as
    /// deciding who reaches the app at all (what an org officer does). Fusing them
    /// would either hand app admins the roster or hand partners the app's admin
    /// surface — both wrong, in opposite directions.
    ///
    /// Note this DOES let a `manage_apps` partner edit the client's team roster.
    /// That is intended — a partner curating audiences for apps it manages needs
    /// the audiences — but it is reach into org membership data, so if teams ever
    /// gate something other than apps, that consumer needs its own action rather
    /// than riding this one.
    AppAccessManage,
    /// Open a custom app's **non-production** environment — its staging host
    /// today (`internal-docs/2026-09-10-custom-app-environments-design.md`
    /// §3.3), and any later non-production surface. Oxy staff holding
    /// `develop_apps` over the app's org, and nobody else.
    ///
    /// Customers never build apps themselves, so no tenant standing reaches an
    /// unreleased build: not an org officer, not an `app_members` admin, and not
    /// a partner — not even one holding `develop_apps`, which reads the org's
    /// production data but does not ship its apps. A staffer who is also a
    /// member of the org still reaches it: this is staff work, and membership
    /// neither adds to it nor takes it away.
    ///
    /// The same audience as the staff draft preview it replaces
    /// (`globals::platform_reaches(.., Cap::DevelopApps, org)`), which is its
    /// `existing_allow`.
    AppNonProduction,
    /// Change what happens to an org's **app events**, the staff tools behind
    /// `oxyc events` (app events design §6.8): redeliver, replay, discard and
    /// purge, and a non-production environment's events switch. Oxy staff
    /// whose grant carries `manage_apps` over the org (scope consulted, admin
    /// ceiling), and nobody else.
    ///
    /// The same ring as [`Action::AppNonProduction`] with the lifecycle
    /// capability instead of the build one: queueing an app's listener again,
    /// deleting events and switching delivery on is operating the org's apps,
    /// what `manage_apps` means. A separate action so the guard logs under its
    /// own name. Deliberately NOT an org officer or an `app_members` admin
    /// (they read these events, through [`Action::AppAdmin`], but customers do
    /// not run their apps' plumbing), and not a partner. Membership neither
    /// grants nor blocks it: this is a staff tool.
    AppEventsManage,
    /// Check a build on a custom app's **staging**, as the promote checks' runner
    /// does (`custom_apps_build_checks`, driven by `oxyc checks run --report` on a
    /// GitHub Actions runner). Two things and no more:
    ///
    /// - **read** staging: its pages and assets, the runtime's ready beacon, and
    ///   the app's own data-plane READ calls (`/query`, `/semantic-query`). Never
    ///   a `/fn` call and never a write: the serve tree refuses the checker
    ///   everything but a `GET`/`HEAD` and the beacon, so a page that calls a
    ///   function as it mounts sees that call refused;
    /// - **record what the build's checks found**, through the four runner routes
    ///   (`POST …/checks/claim`, `POST …/checks/functions/settle`, `GET
    ///   …/checks/stylesheets`, `POST …/checks/report`) and no other write. A
    ///   claim also starts the build's own `"check": true` functions on staging,
    ///   which the platform runs itself; the checker never calls one.
    ///
    /// Oxy staff holding [`Cap::CheckApps`] over the app's org — in practice the
    /// `app_checker` service token, [`PlatformRole::AppChecker`] — and only when
    /// the decision names [`EnvFacet::Staging`]: never production, a sandbox, or a
    /// decision that names no environment.
    ///
    /// Deliberately NOT [`Action::AppNonProduction`]. That action is asked by every
    /// non-production staff tool — an environment's secrets, tail, logs, schedules,
    /// held writes, promote — none of which a checker may reach, and its holders
    /// (staff with `develop_apps`) read every environment. A call site that admits
    /// the checker asks this action BESIDE `AppNonProduction`; every other call site
    /// never names it, which is what keeps the checker out of them. No tenant
    /// standing reaches it, and no partner: it is the platform checking a build.
    AppCheck,
    /// Check a custom app's **production**, read-only, as the promote checks'
    /// runner does after a production move (`production_smoke`) and while it
    /// compares a staging build with what production serves (`changes`). The
    /// same reach [`Action::AppCheck`] has on staging, on production, and stated
    /// apart so the model says it:
    ///
    /// - **read** production: its pages and assets, the runtime's ready beacon,
    ///   and the app's own data-plane READ calls (`/query`, `/semantic-query`).
    ///   Never a `/fn` call and never a write: the serve tree's fence is the
    ///   same on every environment. Its visits write no usage (no view event,
    ///   no pageview or beacon row, no serve event);
    /// - **record what a production attempt found**, through the runner routes
    ///   of an attempt whose environment is production, and no other write.
    ///
    /// Oxy staff holding [`Cap::CheckApps`] over the app's org (in practice the
    /// `app_checker` service token) and only when the decision names
    /// [`EnvFacet::Production`]: never staging (that is [`Action::AppCheck`]), a
    /// sandbox, or a decision that names no environment.
    ///
    /// Deliberately NOT [`Action::AppAccess`], which every production door asks
    /// of a viewer: the function route, logs, health and debug ask it too, and
    /// none of them is the checker's. A call site that admits the checker on
    /// production asks this action BESIDE what production already asks, and
    /// only at the page, the two data-plane reads and the runner routes. No
    /// tenant standing reaches it, and no partner.
    AppCheckProduction,
    /// Promote a custom app's build to production **past its promote checks**
    /// (`override_checks` on a production move, `custom_apps_promote::checks_override`):
    /// clear `checks_not_passed`, `checks_running` and `changes_not_seen` with a
    /// reason, which is audited. It clears nothing else, and it is asked BESIDE
    /// whatever the move itself needs: this decides who may wave the checks, not
    /// who may promote.
    ///
    /// Two ways in, and only two:
    ///
    /// - **An owner or admin of the app's org**: a person whose `org_members` role
    ///   is owner or admin. A token carries it only at an admin ceiling over the
    ///   app's workspace.
    /// - **Oxy staff standing in as one**, the operator override every org ring
    ///   has (what an assume session gives staff), here asking for
    ///   [`Cap::ManageApps`] over the app's org: the capability a promote already
    ///   needs. Like every override it is conditioned on NOT being a member: a
    ///   staff member who is a plain member of the org is a plain member there.
    ///
    /// Deliberately NOT: the org's **service account**, admin or not (so not a CI
    /// run token either, which acts as one); an `app_members` admin; a plain
    /// member; a partner, whatever its capabilities; a sandbox agent token; an
    /// app's own credential. Shipping a build nothing vouched for is a person's
    /// decision, taken by someone answerable for the org or for the platform.
    /// (A legacy publish token is its minter with no narrowing fact, so the call
    /// site refuses it by its marker before asking.)
    AppPromoteOverride,
    /// Rename a workspace (`ensure_org_admin_or_workspace_creator`): an org
    /// owner/admin, OR the plain member who CREATED that workspace. The creator half
    /// is the only place a `created_by` self-claim grants a workspace action, so it
    /// gets its own ring rather than widening the general self rule.
    WorkspaceRename,
    /// Delete a git namespace (`github::namespaces`): an org owner/admin, OR the
    /// member who created it. Same shape as [`Action::WorkspaceRename`] — org admin or the
    /// creator — which is why they share a ring instead of each re-deriving it.
    NamespaceDelete,
    /// Flip a workspace's Oxy-access switch (`workspace_oxy_access`): a **real**
    /// workspace owner/admin. The global-operator override is rejected on purpose —
    /// staff must not be able to self-grant access to a tenant's workspace.
    WorkspaceOxyAccess,
    /// Create, refresh, delete or OPEN a workspace **preview** — a branch compiled
    /// into a revision that is never promoted, which the serve fleet pins for a
    /// request carrying `?branch=`. Oxy staff only: customers do not build or change
    /// workspaces, Oxy does, so an unmerged branch is staff tooling.
    ///
    /// Staff whose grant carries `OperatePlatform` over the workspace's org — scope
    /// consulted, because the resource is a tenant's workspace, not the console.
    /// Deliberately NOT: an org owner/admin/member (tenant standing is not staff
    /// standing), a managing partner, or an App Operator, whose grant is custom
    /// apps and nothing else. Membership neither grants nor blocks it: a staffer
    /// who is also a member of the org is still staff, and this is a staff tool
    /// rather than a tenant role the override could out-rank.
    WorkspacePreview,
    /// Create a workspace in an org: the demo, the blank one and the GitHub
    /// import (`POST /orgs/{org_id}/onboarding/{demo,new,github}`). Oxy staff only:
    /// customers do not build, so a customer org admin cannot stand up a workspace
    /// and its setup wizard.
    ///
    /// The same ring as [`Action::WorkspacePreview`] and for the same reason —
    /// staff whose grant carries `OperatePlatform` over the org, scope consulted. It
    /// is a separate action so the guard logs under its own name and the two can be
    /// tightened apart. Callers also pass the org-admin door, which an operator
    /// acting as a tenant clears with the synthetic Owner role.
    WorkspaceProvision,
    /// Use the **Factory** in a workspace — the IDE and back office under `/ide`, and
    /// every workspace route that authors or operates the workspace's definitions
    /// rather than serving a customer (`server::factory_access` holds the route
    /// list). Customers do not build, so no workspace role and no plain org
    /// membership means this.
    ///
    /// Three ways in, and only three:
    ///
    /// - **Oxy staff** whose grant carries `OperatePlatform` over the workspace's org
    ///   (scope consulted). Membership neither grants nor blocks it, like
    ///   [`Action::WorkspacePreview`], and for the same reason: this is a staff tool,
    ///   not a tenant role the operator override could out-rank.
    /// - **An owner or admin of the workspace's org** — a person whose `org_members`
    ///   role is owner or admin, with no grant needed (decided 2026-10-27). A token
    ///   carries this only with an admin ceiling over the workspace, as every officer
    ///   term does.
    /// - **A real member of the workspace's org** holding a row in
    ///   `workspace_factory_grants` for THIS workspace
    ///   ([`PrincipalFacts::factory_workspaces`]). The grant is a filter on the org,
    ///   never a way into it: an ex-member's leftover row opens nothing.
    ///
    /// Deliberately NOT: a plain org member without a grant, a workspace owner or
    /// admin by that workspace role alone, an admin service account, a managing
    /// partner, or an App Operator. A token needs a member ceiling over the workspace
    /// to carry a grant, and an admin ceiling to carry staff reach or an officer's
    /// role.
    FactoryUse,
    /// **Check a branch compiles**: queue a staging compile of one branch of the
    /// workspace (`POST /{workspace_id}/compile/staging`) and read where it stands
    /// (`GET …/compile/staging/status`). A staging revision is never promoted and
    /// nothing that picks a revision by itself lands on one, so this changes no
    /// served state: it is the customer CI gate (`oxyc compile <branch> --wait`).
    ///
    /// Two ways in, and only two:
    ///
    /// - **A person who may use the Factory here AND edit the workspace** —
    ///   [`Action::FactoryUse`] and [`Action::WorkspaceEdit`] both, which is exactly
    ///   what the two routes asked of a person before this action existed (the
    ///   Factory gate, then `WorkspaceEditor`). Unchanged for every person.
    /// - **The org's service account acting through a CI run token** (`oxy_ci_`,
    ///   minted by a trust policy for one GitHub Actions run:
    ///   [`TokenReach::ci_run`]), at any ceiling its grants give it over the
    ///   workspace — a `viewer` grant included. That is the narrow grant open
    ///   question 2 of `internal-docs/oxy-cli-to-oxyc.md` chose (decided 2026-11-21)
    ///   instead of making the account an editor: it may check a branch, and
    ///   nothing else a viewer could not already do.
    ///
    /// Deliberately NOT: the same account through its own long-lived token
    /// (`oxy_sat_`) — a CI gate runs as a CI run; a workspace viewer who is a person;
    /// an account of another org; a sandbox agent token; an app's credential.
    CompileCheck,

    // ── Partner ceiling (one action per PartnerCapability) ────────────────────
    // The partner tier shipped a whole second decision engine of its own. These absorb
    // it so there is ONE place that states the entire authority model. Each is "the
    // partner I am acting as holds <capability> over this client".
    PartnerManageMembers,
    PartnerManageApps,
    PartnerDevelopApps,
    PartnerViewAudit,
    PartnerManageBilling,
    PartnerManageSecrets,
    PartnerCreateOrgs,
    PartnerManageOrgSettings,

    // ── Platform (Oxy's own operator surfaces) ────────────────────────────────
    // These are not org-scoped: they target the `Platform` singleton, so no org set and
    // no grant SCOPE is consulted — a scoped operator passes the door and the handler
    // filters the rows. Each names the capability its surface is actually about, which
    // is what lets one console serve several staff roles.
    /// The staff console **door** (`oxy_owner_or_app_admin_guard`): holds any platform
    /// standing at all. This is the outer `/admin/*` nest and nothing more — passing it
    /// means "you are staff", not "you may use this section". Every section escalates
    /// to its own capability action below, the same way billing already escalates via
    /// `route_layer`.
    PlatformOps,
    /// The custom-app registry and its publish tokens (`/admin/apps`,
    /// `/admin/app-publish-tokens`, `/customer-apps`) — [`Cap::ManageApps`].
    PlatformApps,
    /// The cross-tenant explorer (`/admin/explorer`) — reading tenants' threads and
    /// state as staff. [`Cap::ViewTenants`].
    PlatformExplorer,
    /// The staff audit log (`/admin/audit`) — [`Cap::ViewAudit`].
    PlatformAudit,
    /// Org administration: settings, subdomains, workspace administration, deletion
    /// (`/admin/orgs`, `/admin/org-subdomains`, `/admin/workspaces`) —
    /// [`Cap::ManageOrgSettings`].
    PlatformOrgs,
    /// Creating a tenant org (`POST /admin/orgs`) — [`Cap::CreateOrgs`]. Split from
    /// [`Action::PlatformOrgs`] because creating a tenant and being able to delete one
    /// are different powers, and the partner tier already draws the line there.
    PlatformOrgCreate,
    /// Staff user administration (`/admin/users`) — [`Cap::ManageMembers`].
    PlatformUsers,
    /// The partner registry (`/admin/partners`) — [`Cap::ManagePartners`].
    PlatformPartners,
    /// Oxy's own machinery: internal jobs, compiles, serve routing, platform metrics,
    /// workspace health — [`Cap::OperatePlatform`].
    PlatformOperate,
    /// Provision and inspect an org's OLTP Postgres from the admin console —
    /// [`Cap::OperatePlatform`].
    ///
    /// Deliberately NOT [`Cap::ManageApps`]: provisioning creates a billable
    /// database at the provider, so an App Operator — who ships apps and
    /// nothing else — must not reach it.
    ///
    /// Reading and provisioning share one action because the read already
    /// exposes the host and the schema layout; splitting them would imply a
    /// tier that can see a tenant's database shape but not act on it, which is
    /// not a distinction anyone has asked for.
    PlatformOltp,
    /// Staff provisioning a tenant's **Airhouse warehouse** from the admin
    /// console.
    ///
    /// The same ring as [`Self::PlatformOltp`] — both are "operate the
    /// platform's data plane on a tenant's behalf", and a grant that could
    /// create one but not the other would need a story for why. A separate
    /// *action* even so, because the action name is what lands in an audit row
    /// and in the grant UI: riding `PlatformOltp` recorded an Airhouse act
    /// under OLTP's name. Same authority, honest vocabulary.
    PlatformAirhouse,
    /// A partner provisioning OLTP for one of its client orgs —
    /// [`Cap::ManageOrgSettings`], the same capability that already covers
    /// changing what a client org is configured with.
    ///
    /// Separate from [`Self::PlatformOltp`] because the two are asked of
    /// different resources: a platform action is pinned to the Platform
    /// singleton and filtered by scope, a partner action names the partner and
    /// the client org. That is why there is no single "staff or partner" ring.
    ///
    /// **Modeled ahead of its routes, deliberately.** No handler takes this
    /// yet — partner-scoped OLTP management is not wired — but the ring and its
    /// differential cases exist so the authorization is settled before the
    /// surface ships, not bolted on after. An unrouted action is inert: nothing
    /// grants it, so it cannot widen access. When the partner OLTP routes land,
    /// they take this via `enforce_guard`, not a hand-rolled check.
    PartnerManageOltp,
    /// The grant table (`/admin/app-admins`) — [`Cap::ManagePlatformGrants`].
    ///
    /// **This action is a door, not a decision.** It answers "may this principal
    /// administer grants at all", which is necessary and nowhere near sufficient: the
    /// question that actually matters is whether they may administer *this* grant, and
    /// that compares two standings, so no `Action` can express it. The handler must
    /// also pass the target row through [`may_delegate`]. Gating the route and stopping
    /// there re-opens exactly the escalation the owner-only guard existed to prevent.
    ///
    /// The same two-step as scope: the capability gates the verb, the row-level fence
    /// filters the rows.
    ///
    /// It is also the door of `/admin/standing-tokens`: the personal API tokens that
    /// carry `platform` or `partner` standing, which are this grant in credential form.
    /// Those two routes only list and revoke, and a revoke widens nothing, so they take
    /// no [`may_delegate`] fence. Their second step is on the caller, not the row: the
    /// handlers admit an **unbounded** grant only, because such a token is a credential
    /// for the whole deployment and no subset of them belongs to a grant bounded to
    /// some orgs.
    PlatformGrants,
    /// The owner-exclusive surfaces — and the ONLY place the two operator tiers differ:
    /// destructive or irreversible operations (deleting the master org, demoting other
    /// admins), plus the Billing queue. A global **owner** only.
    PlatformOwnerOnly,
}

impl Action {
    pub const ALL: [Action; 64] = [
        Action::OrgRead,
        Action::ManageLocations,
        Action::ManageOrgRoles,
        Action::ManageDocuments,
        Action::ManageAssignments,
        Action::FrontlineDeviceManage,
        Action::KioskDeviceCall,
        Action::ServiceAccountManage,
        Action::TokenInventoryView,
        Action::TokenGrantRevoke,
        Action::TokenPolicyManage,
        Action::MemberInvite,
        Action::MemberSetRole,
        Action::MemberRemove,
        Action::OrgBilling,
        Action::OrgOwnerManage,
        Action::OrgReadStrict,
        Action::WorkspaceManage,
        Action::WorkspaceEdit,
        Action::SourceUploadReport,
        Action::ExperimentPrice,
        Action::ExperimentAuthor,
        Action::ExperimentRegister,
        Action::ExperimentApplyWriteBack,
        Action::ExperimentAbort,
        Action::AppAccess,
        Action::AppCall,
        Action::WorkspaceDataAccess,
        Action::AppAdmin,
        Action::AppAccessManage,
        Action::AppNonProduction,
        Action::AppEventsManage,
        Action::AppCheck,
        Action::AppCheckProduction,
        Action::AppPromoteOverride,
        Action::WorkspaceRename,
        Action::NamespaceDelete,
        Action::WorkspaceOxyAccess,
        Action::WorkspacePreview,
        Action::WorkspaceProvision,
        Action::FactoryUse,
        Action::CompileCheck,
        Action::PartnerManageMembers,
        Action::PartnerManageApps,
        Action::PartnerDevelopApps,
        Action::PartnerViewAudit,
        Action::PartnerManageBilling,
        Action::PartnerManageSecrets,
        Action::PartnerCreateOrgs,
        Action::PartnerManageOrgSettings,
        Action::PartnerManageOltp,
        Action::PlatformOltp,
        Action::PlatformAirhouse,
        Action::PlatformOps,
        Action::PlatformApps,
        Action::PlatformExplorer,
        Action::PlatformAudit,
        Action::PlatformOrgs,
        Action::PlatformOrgCreate,
        Action::PlatformUsers,
        Action::PlatformPartners,
        Action::PlatformOperate,
        Action::PlatformGrants,
        Action::PlatformOwnerOnly,
    ];

    /// Stable log id. This is what appears in the `authz` tracing output, so treat it
    /// as a wire contract: renaming a variant is free, renaming its id breaks whatever
    /// is grepping the logs.
    fn as_str(self) -> &'static str {
        match self {
            Action::OrgRead => "org_read",
            Action::ManageLocations => "manage_locations",
            Action::ManageOrgRoles => "manage_org_roles",
            Action::ManageDocuments => "manage_documents",
            Action::ManageAssignments => "manage_assignments",
            Action::FrontlineDeviceManage => "frontline_device_manage",
            Action::KioskDeviceCall => "kiosk_device_call",
            Action::ServiceAccountManage => "service_account_manage",
            Action::TokenInventoryView => "token_inventory_view",
            Action::TokenGrantRevoke => "token_grant_revoke",
            Action::TokenPolicyManage => "token_policy_manage",
            Action::MemberInvite => "member_invite",
            Action::MemberSetRole => "member_set_role",
            Action::MemberRemove => "member_remove",
            Action::OrgBilling => "org_billing",
            Action::OrgOwnerManage => "org_owner_manage",
            Action::OrgReadStrict => "org_read_strict",
            Action::WorkspaceManage => "workspace_manage",
            Action::WorkspaceEdit => "workspace_edit",
            Action::SourceUploadReport => "source_upload_report",
            Action::ExperimentPrice => "experiment_price",
            Action::ExperimentAuthor => "experiment_author",
            Action::ExperimentRegister => "experiment_register",
            Action::ExperimentApplyWriteBack => "experiment_apply_write_back",
            Action::ExperimentAbort => "experiment_abort",
            Action::AppAccess => "app_access",
            Action::AppCall => "app_call",
            Action::WorkspaceDataAccess => "workspace_data_access",
            Action::AppAdmin => "app_admin",
            Action::AppAccessManage => "app_access_manage",
            Action::AppNonProduction => "app_non_production",
            Action::AppEventsManage => "app_events_manage",
            Action::AppCheck => "app_check",
            Action::AppCheckProduction => "app_check_production",
            Action::AppPromoteOverride => "app_promote_override",
            Action::WorkspaceRename => "workspace_rename",
            Action::NamespaceDelete => "namespace_delete",
            Action::WorkspaceOxyAccess => "workspace_oxy_access",
            Action::WorkspacePreview => "workspace_preview",
            Action::WorkspaceProvision => "workspace_provision",
            Action::FactoryUse => "factory_use",
            Action::CompileCheck => "compile_check",
            // Ids match PartnerCapability::as_str, prefixed — the partner tier's own
            // policy uses the bare cap name; these live in the shared action space.
            Action::PartnerManageMembers => "partner_manage_members",
            Action::PartnerManageApps => "partner_manage_apps",
            Action::PartnerDevelopApps => "partner_develop_apps",
            Action::PartnerViewAudit => "partner_view_audit",
            Action::PartnerManageBilling => "partner_manage_billing",
            Action::PartnerManageSecrets => "partner_manage_secrets",
            Action::PartnerCreateOrgs => "partner_create_orgs",
            Action::PartnerManageOrgSettings => "partner_manage_org_settings",
            Action::PartnerManageOltp => "partner_manage_oltp",
            Action::PlatformOltp => "platform_oltp",
            Action::PlatformAirhouse => "platform_airhouse",
            Action::PlatformOps => "platform_ops",
            Action::PlatformApps => "platform_apps",
            Action::PlatformExplorer => "platform_explorer",
            Action::PlatformAudit => "platform_audit",
            Action::PlatformOrgs => "platform_orgs",
            Action::PlatformOrgCreate => "platform_org_create",
            Action::PlatformUsers => "platform_users",
            Action::PlatformPartners => "platform_partners",
            Action::PlatformOperate => "platform_operate",
            Action::PlatformGrants => "platform_grants",
            Action::PlatformOwnerOnly => "platform_owner_only",
        }
    }

    /// Which authority ring the action requires.
    fn ring(self) -> Ring {
        match self {
            Action::OrgRead => Ring::Read,
            Action::KioskDeviceCall => Ring::KioskDevice,
            Action::MemberInvite | Action::MemberSetRole | Action::MemberRemove => Ring::OrgAdmin,
            Action::ManageLocations
            | Action::ManageOrgRoles
            | Action::ManageDocuments
            | Action::ManageAssignments
            | Action::FrontlineDeviceManage => Ring::OrgAdmin,
            // API access is the org's own shape too: who and what may act in it.
            Action::ServiceAccountManage
            | Action::TokenInventoryView
            | Action::TokenGrantRevoke
            | Action::TokenPolicyManage => Ring::OrgAdmin,
            Action::OrgBilling => Ring::OrgAdminStrict,
            Action::OrgOwnerManage => Ring::OwnerOnly,
            Action::OrgReadStrict => Ring::MemberStrict,
            Action::WorkspaceManage | Action::ExperimentAbort | Action::ExperimentRegister => {
                Ring::WorkspaceAdmin
            }
            Action::WorkspaceEdit
            | Action::SourceUploadReport
            | Action::ExperimentPrice
            | Action::ExperimentAuthor
            | Action::ExperimentApplyWriteBack => Ring::WorkspaceEdit,
            Action::AppAccess | Action::AppCall => Ring::AppAccess,
            Action::WorkspaceDataAccess => Ring::WorkspaceData,
            Action::AppAdmin => Ring::AppAdmin,
            Action::AppAccessManage => Ring::AppGrant,
            Action::AppNonProduction => Ring::StaffReach(Cap::DevelopApps),
            Action::AppEventsManage => Ring::StaffReach(Cap::ManageApps),
            Action::AppCheck => Ring::StagingCheck(Cap::CheckApps),
            Action::AppCheckProduction => Ring::ProductionCheck(Cap::CheckApps),
            Action::AppPromoteOverride => Ring::PromoteOverride,
            Action::WorkspaceRename | Action::NamespaceDelete => Ring::OrgAdminOrCreator,
            Action::WorkspaceOxyAccess => Ring::WorkspaceAdminStrict,
            Action::WorkspacePreview | Action::WorkspaceProvision => {
                Ring::StaffReach(Cap::OperatePlatform)
            }
            Action::FactoryUse => Ring::Factory,
            Action::CompileCheck => Ring::CompileCheck,
            Action::PartnerManageMembers => Ring::PartnerCap(Cap::ManageMembers),
            Action::PartnerManageApps => Ring::PartnerCap(Cap::ManageApps),
            Action::PartnerDevelopApps => Ring::PartnerCap(Cap::DevelopApps),
            Action::PartnerViewAudit => Ring::PartnerCap(Cap::ViewAudit),
            Action::PartnerManageBilling => Ring::PartnerCap(Cap::ManageBilling),
            Action::PartnerManageSecrets => Ring::PartnerCap(Cap::ManageSecrets),
            Action::PartnerCreateOrgs => Ring::PartnerCap(Cap::CreateOrgs),
            Action::PartnerManageOrgSettings => Ring::PartnerCap(Cap::ManageOrgSettings),
            Action::PartnerManageOltp => Ring::PartnerCap(Cap::ManageOrgSettings),
            // One arm for the three that share this ring: operating the
            // platform, and provisioning either data plane on a tenant's
            // behalf. Both sides of the merge added `PlatformAirhouse` to a
            // different arm — same ring, so behaviour was identical and only
            // the unreachable-pattern warning said so.
            Action::PlatformOltp | Action::PlatformAirhouse | Action::PlatformOperate => {
                Ring::PlatformCap(Cap::OperatePlatform)
            }
            Action::PlatformOps => Ring::PlatformAny,
            Action::PlatformApps => Ring::PlatformCap(Cap::ManageApps),
            Action::PlatformExplorer => Ring::PlatformCap(Cap::ViewTenants),
            Action::PlatformAudit => Ring::PlatformCap(Cap::ViewAudit),
            Action::PlatformOrgs => Ring::PlatformCap(Cap::ManageOrgSettings),
            Action::PlatformOrgCreate => Ring::PlatformCap(Cap::CreateOrgs),
            Action::PlatformUsers => Ring::PlatformCap(Cap::ManageMembers),
            Action::PlatformPartners => Ring::PlatformCap(Cap::ManagePartners),
            Action::PlatformGrants => Ring::PlatformCap(Cap::ManagePlatformGrants),
            Action::PlatformOwnerOnly => Ring::GlobalOwnerOnly,
        }
    }
}

/// A capability — the atom of authority in this model. **One vocabulary, two tiers.**
///
/// A capability names a *kind of power*, never who holds it. Both operator tiers grant
/// subsets of this same set:
///
/// * the **partner** ceiling is the first eight, one-to-one with `PartnerCapability`
///   (`cap_of` maps into them);
/// * the **platform** ceiling ([`PlatformStanding`]) may grant any of them, including
///   the three that have no partner analogue — a distributor never operates Oxy itself,
///   manages the partner registry, or reads across every tenant.
///
/// That asymmetry is the point, not an accident: `PartnerCapability` stays exhaustive at
/// eight, so adding a platform-only capability here cannot silently widen a partner.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Cap {
    ManageMembers,
    ManageApps,
    DevelopApps,
    ViewAudit,
    ManageBilling,
    ManageSecrets,
    CreateOrgs,
    ManageOrgSettings,

    // ── Platform-only (no `PartnerCapability` analogue) ───────────────────────
    /// Read-only reach into a tenant that the principal is not a member of — the
    /// support engineer's capability. Gates the staff half of [`Ring::Read`] and the
    /// admin explorer. Deliberately separate from [`Cap::ViewAudit`], which is the
    /// audit log specifically: seeing a tenant's threads is not reading its audit
    /// trail, and a role may want either without the other.
    ViewTenants,
    /// Administer the partner registry — create partners, edit their ceilings and
    /// client assignments. Platform-only by construction: a partner that could grant
    /// itself capabilities would make the ceiling meaningless.
    ManagePartners,
    /// Operate Oxy's own machinery: the worker fleet console, compile history, serve
    /// routing, platform metrics, workspace health. Infrastructure, not tenant data.
    OperatePlatform,
    /// Administer the **platform-grant table itself** — issue, re-role, re-scope and
    /// revoke other people's staff standing.
    ///
    /// This capability was owner-only for one release, on the reasoning that "a
    /// capability that could edit the grant table would let its holder widen their own
    /// grant, and the ceiling would mean nothing". That objection is real, and it is
    /// answered by [`may_delegate`] rather than by withholding the capability: a write
    /// is admissible only against a grant **strictly weaker** than the writer's own, so
    /// the one row a holder can never touch is their own. Holding this is therefore the
    /// authority to delegate *downward*, which is not the authority to escalate.
    ///
    /// Gating the door on it and nothing else would still be a hole — the guard sees a
    /// verb, not the target row. Both halves are required; see [`Action::PlatformGrants`].
    ManagePlatformGrants,
    /// Check a custom app's build: read its **staging** and record what its
    /// checks found ([`Action::AppCheck`]), and read its **production** the same
    /// way for the checks that look at production
    /// ([`Action::AppCheckProduction`]). The platform checker's one capability,
    /// and the whole of [`PlatformRole::AppChecker`]. No data-plane reach beyond
    /// an app's own two read calls on those two environments, no lifecycle
    /// power, nothing on the platform tier.
    CheckApps,
}

impl Cap {
    /// Every capability — the full platform ceiling. The partner ceiling is the first
    /// eight; see `PartnerCapability::ALL`, which stays at eight on purpose.
    pub const ALL: [Cap; 13] = [
        Cap::ManageMembers,
        Cap::ManageApps,
        Cap::DevelopApps,
        Cap::ViewAudit,
        Cap::ManageBilling,
        Cap::ManageSecrets,
        Cap::CreateOrgs,
        Cap::ManageOrgSettings,
        Cap::ViewTenants,
        Cap::ManagePartners,
        Cap::OperatePlatform,
        Cap::ManagePlatformGrants,
        Cap::CheckApps,
    ];

    /// Stable id, and a wire contract: it lands in the `authz` tracing output and is
    /// serialized outward on `/user` and the admin grant API, which the frontend gates
    /// its nav on. Renaming a variant is free; renaming an id silently empties a
    /// console.
    ///
    /// **Not** persisted — the grant table stores `role` and `scope_all`, and
    /// capabilities are derived from the role by [`PlatformRole::caps`]. That is what
    /// keeps a role's meaning editable in code rather than by `UPDATE`.
    pub fn as_str(self) -> &'static str {
        match self {
            Cap::ManageMembers => "manage_members",
            Cap::ManageApps => "manage_apps",
            Cap::DevelopApps => "develop_apps",
            Cap::ViewAudit => "view_audit",
            Cap::ManageBilling => "manage_billing",
            Cap::ManageSecrets => "manage_secrets",
            Cap::CreateOrgs => "create_orgs",
            Cap::ManageOrgSettings => "manage_org_settings",
            Cap::ViewTenants => "view_tenants",
            Cap::ManagePartners => "manage_partners",
            Cap::OperatePlatform => "operate_platform",
            Cap::ManagePlatformGrants => "manage_platform_grants",
            Cap::CheckApps => "check_apps",
        }
    }

    /// Parse an id back. The inverse of [`Self::as_str`], kept as a pair so the
    /// round-trip is testable and so a caller receiving a capability id over the wire
    /// (an SDK, a future policy import) can resolve it without re-deriving the mapping.
    ///
    /// Deliberately **not** load-bearing today: capabilities are derived from
    /// [`PlatformRole::caps`], never read back from storage, so nothing in production
    /// calls this. If that changes, note the fail-closed rule the loader already applies
    /// to roles — an unrecognised id must drop the grant, not be guessed at.
    pub fn from_str(s: &str) -> Option<Cap> {
        Cap::ALL.into_iter().find(|c| c.as_str() == s)
    }
}

/// Where a grant reaches. The second axis of every operator standing: capabilities say
/// **what**, scope says **where**.
///
/// `Scope::All` is not a wildcard org set — it is the absence of a boundary, which is
/// why it can't be spelled as `Orgs(every_org)`: an unbounded grant must keep covering
/// orgs created after it was issued.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Scope {
    /// Every org, present and future.
    #[default]
    All,
    /// Exactly these orgs. An empty vector reaches nothing — fail closed.
    Orgs(Vec<Uuid>),
}

impl Scope {
    pub fn covers(&self, org_id: Uuid) -> bool {
        match self {
            Scope::All => true,
            Scope::Orgs(orgs) => orgs.contains(&org_id),
        }
    }

    pub fn is_all(&self) -> bool {
        matches!(self, Scope::All)
    }

    /// Does this scope wholly contain `other`? The subset test [`may_delegate`] uses to
    /// stop a bounded operator issuing a grant that reaches further than their own.
    ///
    /// `All ⊇ everything`, including `All`. A bounded scope can never contain `All` —
    /// that asymmetry is the entire point, and writing it as `covers` over a list would
    /// silently return `true` for `Orgs([]) ⊇ Orgs([])`, which is harmless, versus
    /// `Orgs([a]) ⊇ All`, which is the escalation.
    pub fn contains(&self, other: &Scope) -> bool {
        match (self, other) {
            (Scope::All, _) => true,
            (Scope::Orgs(_), Scope::All) => false,
            (Scope::Orgs(mine), Scope::Orgs(theirs)) => theirs.iter().all(|o| mine.contains(o)),
        }
    }
}

/// A named preset over (capabilities × scope) — what a human calls "a role".
///
/// The preset is the unit that is **stored and administered**; the capability list is
/// the unit the model **decides** with. Keeping the expansion here rather than in the
/// database is what preserves the crate's policy-as-code stance: a role's meaning
/// changes by editing this file and shipping it, never by an UPDATE.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PlatformRole {
    /// Oxy ops. Everything except the owner-exclusive surfaces (the Billing queue and
    /// the grant table itself), which are gated by [`Ring::GlobalOwnerOnly`] and are
    /// therefore not expressible as a capability at all.
    GlobalAdmin,
    /// Ships and develops custom apps, and nothing else. Holds no capability that
    /// reaches org membership, org settings, billing, the partner registry, or Oxy's
    /// own infrastructure — so every tenant ring that isn't about apps evaluates to
    /// `false` for them, including org deletion.
    AppOperator,
    /// The promote checks' runner (`custom_apps_build_checks`): reads a custom
    /// app's staging and production and records what the build's checks found,
    /// and nothing else: one capability, [`Cap::CheckApps`]. Held by a **service token**
    /// (`OXY_SERVICE_TOKENS`), never by a person: the platform-grant API refuses
    /// to write it ([`Self::is_grantable`]).
    AppChecker,
}

impl PlatformRole {
    pub const ALL: [PlatformRole; 3] = [
        PlatformRole::GlobalAdmin,
        PlatformRole::AppOperator,
        PlatformRole::AppChecker,
    ];

    /// The capabilities the role expands to.
    pub fn caps(self) -> Vec<Cap> {
        match self {
            // Everything a capability can express. `ManageBilling` is deliberately
            // absent: platform billing is owner-only and rides
            // [`Ring::GlobalOwnerOnly`], so granting the cap here would imply a reach
            // no ring honours — a lie in the model.
            PlatformRole::GlobalAdmin => Cap::ALL
                .into_iter()
                .filter(|c| *c != Cap::ManageBilling)
                .collect(),
            // The whole role, and the whole point: two capabilities.
            PlatformRole::AppOperator => vec![Cap::ManageApps, Cap::DevelopApps],
            // One capability: check a build on staging.
            PlatformRole::AppChecker => vec![Cap::CheckApps],
        }
    }

    /// Where the role sits in the staff hierarchy. Higher out-ranks lower.
    ///
    /// Exists **only** for [`may_delegate`] — no decision in `allows()` reads it, because
    /// authority comes from capabilities, not from a rank. Comparing ranks to decide
    /// access would reintroduce exactly the "one boolean, nine rings" collapse this model
    /// replaced. Delegation is the one question that is genuinely about relative
    /// standing: may *I* create *you*.
    ///
    /// The Global Owner is deliberately absent. Owner is not a row in this table and not
    /// a preset — it is the env allow-list, so it out-ranks every value here by
    /// construction and [`may_delegate`] short-circuits on it before any rank is read.
    pub fn rank(self) -> u8 {
        match self {
            PlatformRole::AppChecker => 0,
            PlatformRole::AppOperator => 1,
            PlatformRole::GlobalAdmin => 2,
        }
    }

    /// Stable id. Persisted in the platform-grant table — a wire contract.
    pub fn as_str(self) -> &'static str {
        match self {
            PlatformRole::GlobalAdmin => "global_admin",
            PlatformRole::AppOperator => "app_operator",
            PlatformRole::AppChecker => "app_checker",
        }
    }

    /// Parse a stored id. `None` for an unknown role — the loader drops the grant
    /// rather than guessing, so an unrecognised row denies instead of escalating.
    pub fn from_str(s: &str) -> Option<PlatformRole> {
        PlatformRole::ALL.into_iter().find(|r| r.as_str() == s)
    }
}

/// One platform (Oxy-staff) standing: the capability ceiling and where it reaches.
///
/// The deliberate twin of [`PartnerStanding`] minus the `partner_id` — a platform grant
/// is not held *through* anything, which is the only structural difference between the
/// two operator tiers. Both are `(scope, caps)`; both are ceilings; neither can be
/// widened by standing held elsewhere.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlatformStanding {
    /// The role this standing was granted as, kept for display and audit. The
    /// decision reads [`Self::caps`] — never this — so a future custom cap set stays
    /// expressible without the model learning about roles.
    pub role: PlatformRole,
    pub caps: Vec<Cap>,
    pub scope: Scope,
}

impl PlatformStanding {
    /// A standing from a preset.
    pub fn from_role(role: PlatformRole, scope: Scope) -> Self {
        Self {
            role,
            caps: role.caps(),
            scope,
        }
    }

    /// Holds `cap` **anywhere** — scope not consulted. This is the console-door
    /// question ("may you open this staff surface at all"), which has no org to check
    /// against: [`Resource::platform`] is parented to nothing.
    ///
    /// A scoped operator therefore PASSES the door. Narrowing what they see behind it
    /// is a row filter the handler owns — see [`Self::scope`]. Getting this backwards
    /// gives you either a role that 403s on its own console or one that lists every
    /// tenant's apps.
    pub fn holds(&self, cap: Cap) -> bool {
        self.caps.contains(&cap)
    }

    /// Holds `cap` **over `org_id`** — capability AND scope. This is the tenant-reach
    /// question, and it is the only one that may cross an org boundary.
    pub fn grants(&self, cap: Cap, org_id: Uuid) -> bool {
        self.holds(cap) && self.scope.covers(org_id)
    }
}

/// Why a delegation was refused. Carried out to the API so the console can say which
/// bound was hit — "you cannot issue a grant wider than your own" is actionable,
/// "forbidden" sends the operator to ask someone why.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DelegationDenial {
    /// No platform standing at all — not staff.
    NotStaff,
    /// Staff, but this standing does not include [`Cap::ManagePlatformGrants`].
    NoCapability,
    /// The target's role is at or above the actor's own. **This is the arm that refuses
    /// self-edits**, and it does so structurally rather than by comparing identities:
    /// your own row necessarily carries your own role, which is never strictly below it.
    RoleNotBelow,
    /// The target reaches an org the actor's own grant does not.
    ScopeNotContained,
}

impl DelegationDenial {
    /// A stable id for the wire, and the string the console maps to its copy.
    pub fn as_str(self) -> &'static str {
        match self {
            DelegationDenial::NotStaff => "not_staff",
            DelegationDenial::NoCapability => "no_capability",
            DelegationDenial::RoleNotBelow => "role_not_below",
            DelegationDenial::ScopeNotContained => "scope_not_contained",
        }
    }
}

/// **May this principal write a grant of `(target_role × target_scope)`?**
///
/// The delegation bound, and the reason [`Cap::ManagePlatformGrants`] is safe to hand to
/// a Global Admin at all. One rule, stated once:
///
/// > A writable grant must be **strictly weaker** than the writer's own — lower role,
/// > and a scope the writer's own scope wholly contains.
///
/// Three properties fall out of that single sentence rather than needing their own
/// checks, which is why it is written as one:
///
/// * **No self-edit.** Your row carries your role, and a role is not strictly below
///   itself. You cannot re-scope or re-role yourself, so the ceiling holds.
/// * **No peer minting.** A Global Admin cannot create or delete another Global Admin.
///   Who is staff *at the top tier* stays the Global Owner's decision, and a Global
///   Admin cannot manufacture a colleague — or a sockpuppet — to act through.
/// * **No lateral widening.** An operator bounded to Acme can issue App Operators over
///   Acme and nothing else, so a bounded grant cannot launder itself into an unbounded
///   one via a second account.
///
/// Applies identically to create, re-role, re-scope and revoke. **Revoke reads the row
/// being deleted, not the caller's intent** — otherwise a Global Admin deletes a peer's
/// grant, which is both a privilege play and a denial of service on an equal.
///
/// The Global Owner short-circuits: root holds no row, so there is no rank to compare,
/// and a rank lookup for them would find nothing and refuse.
pub fn may_delegate(
    actor: &PrincipalFacts,
    target_role: PlatformRole,
    target_scope: &Scope,
) -> Result<(), DelegationDenial> {
    if actor.is_global_owner {
        return Ok(());
    }
    let standing = actor.platform.as_ref().ok_or(DelegationDenial::NotStaff)?;
    if !standing.holds(Cap::ManagePlatformGrants) {
        return Err(DelegationDenial::NoCapability);
    }
    if target_role.rank() >= standing.role.rank() {
        return Err(DelegationDenial::RoleNotBelow);
    }
    if !standing.scope.contains(target_scope) {
        return Err(DelegationDenial::ScopeNotContained);
    }
    Ok(())
}

impl PrincipalFacts {
    /// Any partner the principal operates that manages `org_id` — the coarse "operates
    /// this client", used where the shipped check is the override path rather than a
    /// specific capability.
    ///
    /// Public as a **fact to read**, not a decision: it says a partner standing
    /// reaches the org, never what it may do there. Ask a ring for that.
    pub fn manages(&self, org_id: Uuid) -> bool {
        self.carries_partner()
            && self
                .partners
                .iter()
                .any(|p| p.client_orgs.contains(&org_id))
    }

    /// A partner the principal operates that manages `org_id` AND holds `cap`. Not
    /// scoped to an acting partner: used where the shipped check resolves the partner
    /// FROM the org (the custom-app data plane), not from the URL.
    fn any_partner_grants(&self, cap: Cap, org_id: Uuid) -> bool {
        self.carries_partner() && self.partners.iter().any(|p| p.grants(cap, org_id))
    }

    /// **Staff reach into a tenant**, gated on the capability that names the ring's
    /// authority and on the grant's scope. The deliberate mirror of
    /// [`Self::any_partner_grants`] — one primitive, both operator tiers.
    ///
    /// This replaces the bare `is_global_admin || is_global_owner` term that used to
    /// appear in nine tenant rings. That term is why a Global Admin could delete any
    /// org: [`Ring::OwnerOnly`] honoured it unconditionally. Now the same ring asks
    /// for [`Cap::ManageOrgSettings`], which an App Operator does not hold.
    ///
    /// The Global **Owner** short-circuit is intentional and is the one place standing
    /// is still a boolean: the owner is Oxy's root, and modelling root as a grant it
    /// could edit buys nothing.
    fn platform_grants(&self, cap: Cap, org_id: Uuid) -> bool {
        self.carries_platform()
            && (self.is_global_owner
                || self
                    .platform
                    .as_ref()
                    .is_some_and(|p| p.grants(cap, org_id)))
    }

    /// Holds `cap` with scope ignored — the platform-console door. See
    /// [`PlatformStanding::holds`] for why scope must not be consulted here.
    fn platform_holds(&self, cap: Cap) -> bool {
        self.carries_platform()
            && (self.is_global_owner || self.platform.as_ref().is_some_and(|p| p.holds(cap)))
    }

    /// Oxy's root, as this credential carries it. A token without `platform`
    /// is not root, whoever its bearer is.
    pub fn is_root(&self) -> bool {
        self.carries_platform() && self.is_global_owner
    }

    /// Any platform standing at all — a Global Owner, or a grant of any shape.
    /// Gates [`Action::PlatformOps`], the "is this person staff" question the outer
    /// `/admin/*` nest asks before any section-specific capability is consulted.
    pub fn is_staff(&self) -> bool {
        self.carries_platform() && (self.is_global_owner || self.platform.is_some())
    }

    /// Any partner standing at all — operates at least one partner, as this
    /// credential carries it. The partner twin of [`Self::is_staff`]: what a
    /// token's `partner` flag needs its owner to hold. It names no capability and
    /// no client, so it gates nothing a partner *does* — that is
    /// [`Self::any_partner_grants`] and `Ring::PartnerCap`.
    pub fn is_partner(&self) -> bool {
        self.carries_partner() && !self.partners.is_empty()
    }

    /// Back-compatible read for display and telemetry: staff who are not the owner.
    /// **Not an authorization primitive** — nothing in [`allows`] reads it, and no
    /// call site should branch on it. Ask for a capability instead.
    pub fn is_global_admin(&self) -> bool {
        self.carries_platform() && self.platform.is_some()
    }

    /// Where this principal's platform grant reaches, for handlers that must filter
    /// rows. `None` = no platform standing; `Some(Scope::All)` = unbounded.
    pub fn platform_scope(&self) -> Option<&Scope> {
        /// The owner's scope is unbounded and has no grant row to borrow from.
        static UNBOUNDED: Scope = Scope::All;
        if !self.carries_platform() {
            return None;
        }
        if self.is_global_owner {
            return Some(&UNBOUNDED);
        }
        self.platform.as_ref().map(|p| &p.scope)
    }
}

/// The authority rings that gate an action (self is handled separately, on
/// `resource.owner`). The difference between [`Ring::OrgAdmin`] and
/// [`Ring::OrgAdminStrict`] is the global-operator override: member management honors
/// it, billing does not. The two workspace rings ride the org→workspace hierarchy (a
/// workspace is a child of its org), so an org role governs its workspaces for free;
/// [`Ring::WorkspaceAdmin`] adds the per-workspace elevation override.
///
/// Deliberately private: a ring is how the model is *stated*, not a vocabulary callers
/// choose from. Callers name an [`Action`] — the thing they are actually doing — and the
/// mapping to a ring is this crate's to decide. Making it public would let a call site
/// pick its own authority level, which is the scatter this crate exists to end.
// `PartialEq` + `Debug` are for the test that asserts every ring is reachable
// from `ALL`: an action list that omits a whole ring leaves that ring untested
// by every sweep, which is the failure this file exists to prevent. Neither
// derive widens the API — `Ring` stays private.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Ring {
    /// Any member of the resource's org, or a global admin/owner.
    Read,
    /// A **real** member of the org — no global override (the `OrgMemberStrict` gate,
    /// so a tenant's member-only reads don't leak to a cross-tenant operator).
    MemberStrict,
    /// A real org owner/admin, a managing partner, OR a global admin/owner reaching
    /// in via the cross-tenant override.
    OrgAdmin,
    /// A **real** org owner/admin only — the global-operator override and partners
    /// are excluded (the `OrgAdminStrict` billing gate).
    OrgAdminStrict,
    /// A real org **owner**, or a global operator via the synthetic-Owner override
    /// (which resolves to Owner). A partner assumes only Admin, so it's excluded
    /// (the `OrgOwner` gate).
    OwnerOnly,
    /// Effective workspace Owner/Admin: org owner/admin (via the hierarchy), a
    /// per-workspace override that elevates a member, a managing partner, or a global
    /// operator (the `WorkspaceAdmin` guard).
    WorkspaceAdmin,
    /// Effective workspace Member or above: any member of the workspace's org (every
    /// org member resolves to ≥ Member; overrides only elevate), a managing partner,
    /// or a global operator (the `WorkspaceEditor` guard).
    WorkspaceEdit,
    /// A custom app, by id (`user_can_access_app`): a real member of the app's org, a
    /// global admin, or a partner with `develop_apps` over the org. NOT the coarse
    /// managed-partner path, and NOT global owner (the check uses app-admin).
    ///
    /// Conditional on `resource.app_restricted`: a restricted app drops the plain
    /// org-membership term and demands a grant (org officers + staff +
    /// develop_apps partner remain). The grant is ANDed with org membership, so a
    /// grant is a filter on the org, never a way into it. A frontline worker enters
    /// only through a grant, restricted or not.
    AppAccess,
    /// A workspace's custom-app data plane (`check_custom_app_gates`): the
    /// unrestricted [`Self::AppAccess`] reach — member, develop_apps staff or
    /// partner — plus a frontline worker holding a grant on an app published from
    /// this workspace. Nothing here can be restricted: the resource is a workspace,
    /// and visibility is a property of an app.
    WorkspaceData,
    /// A custom app's own privileged surface: any org officer (owner/admin), an
    /// `app_members` admin row, or Oxy staff. No partner term — see
    /// [`Action::AppAdmin`].
    AppAdmin,
    /// Who may decide an app's audience: an org officer (owner/admin), Oxy staff, or
    /// a `manage_apps` partner. Distinct from [`Self::AppAdmin`] — that ring includes
    /// app admins and excludes partners; this one is the exact inverse, because
    /// running an app and staffing it are different authorities.
    AppGrant,
    /// Org owner/admin (via the hierarchy) OR the thing's creator — the plain member
    /// who made it may manage it. The creator claim reads `resource.owner`
    /// (`created_by`), and is confined to the actions that opt into this ring, so it
    /// can never leak into a privileged one.
    OrgAdminOrCreator,
    /// A **real** workspace owner/admin — the global-operator override is rejected, so
    /// no Oxy operator (and no partner, which assumes via the same override) can flip
    /// it. The workspace analogue of [`OrgAdminStrict`]; gates the Oxy-access switch,
    /// which only a real org officer may change.
    WorkspaceAdminStrict,
    /// A partner ceiling capability over the resource's org — `client ∈ partner.clients
    /// && cap ∈ partner.caps`, where the partner is the one being **acted as**, not any
    /// partner the principal happens to hold standing through.
    ///
    /// No global or membership term, deliberately: the ceiling is the whole story, so
    /// standing elsewhere cannot widen it.
    PartnerCap(Cap),
    /// Oxy staff holding `cap` **over the resource's org** — scope applied, no
    /// tenant or partner term, and not conditioned on membership. The tenant-side
    /// twin of [`Self::PlatformCap`]: that one gates a platform surface and leaves
    /// scope to the handler; this one is asked of a tenant resource, so the
    /// grant's scope is the whole answer. The ring `globals::platform_reaches`
    /// states for the resolve-an-actor call sites, and the one staff-only tools
    /// used inside one tenant sit on (non-production app hosts, workspace previews).
    ///
    /// No membership, override or partner term, which is what separates it from the
    /// staff half of the tenant rings: those model the synthetic-owner override and
    /// are therefore conditioned on NOT being a member. A staff-only tool has no
    /// tenant role to out-rank, so neither membership nor its absence moves it.
    StaffReach(Cap),
    /// Oxy staff holding `cap` over the resource's org, on a custom app's **staging**
    /// and nowhere else ([`Action::AppCheck`]): the resource must be an app whose
    /// decision names [`EnvFacet::Staging`]. It records the checks' verdicts as
    /// well as reading, so a token carries it only at an admin ceiling, as it does
    /// [`Self::StaffReach`]. Not `StaffReach` with a facet bolted on at the call
    /// site: the model states where it reaches, so no call site can widen it to
    /// production.
    StagingCheck(Cap),
    /// Oxy staff holding `cap` over the resource's org, on a custom app's
    /// **production** and nowhere else ([`Action::AppCheckProduction`]): the
    /// resource must be an app whose decision names [`EnvFacet::Production`].
    /// The twin of [`Self::StagingCheck`], and a ring of its own for the same
    /// reason: the model states where the checker reaches, one environment per
    /// ring, so admitting it to production is an action a call site names and
    /// never a facet it passes. A token carries it only at an admin ceiling.
    ProductionCheck(Cap),
    /// [`Action::AppPromoteOverride`]: a **real** owner or admin of the app's org (a
    /// person), or Oxy staff reaching in through the operator override with
    /// [`Cap::ManageApps`]. An `App` resource only.
    ///
    /// Its own ring because none says exactly this. [`Self::OrgAdmin`] and
    /// [`Self::AppGrant`] admit the org's admin service account and a partner;
    /// [`Self::AppAdmin`] adds an `app_members` admin; [`Self::OrgAdminStrict`]
    /// bars staff. This is the officer term of the strict ring beside the staff
    /// term of the override rings, and nothing else.
    PromoteOverride,
    /// The Factory ([`Action::FactoryUse`]): Oxy staff holding `OperatePlatform` over
    /// the resource's org — exactly [`Self::StaffReach`] — OR an owner or admin of
    /// that org (a person, at an admin ceiling) OR a real member of that org holding
    /// a per-workspace Factory grant for this very workspace. The grant term reads a
    /// workspace resource only: the grant is keyed by workspace, and an org or
    /// platform resource names none.
    ///
    /// Its own ring because it is the one place a staff term and tenant terms meet
    /// on a tool: `StaffReach` has no tenant side, and every tenant ring's staff term
    /// is the synthetic-owner override, conditioned on non-membership. Neither
    /// shape fits "staff, the org's officers, or a member Oxy named".
    Factory,
    /// [`Action::CompileCheck`]: [`Self::Factory`] AND [`Self::WorkspaceEdit`] — what
    /// a person needed for the staging compile routes before the action existed —
    /// OR the resource org's service account through a CI run token
    /// ([`TokenReach::ci_run`]) reaching the workspace at any ceiling.
    ///
    /// Its own ring because no existing one admits a `viewer` ceiling for a write:
    /// every other ring that queues work asks for at least a member.
    CompileCheck,
    /// Platform tier — holds ANY staff standing. The `/admin/*` door only
    /// (`oxy_owner_or_app_admin_guard`); every section behind it escalates to
    /// [`Self::PlatformCap`].
    PlatformAny,
    /// Platform tier — holds `cap`. **Scope is not consulted**: the platform resource
    /// is parented to no org, so a scoped grant passes and the handler filters rows.
    /// The twin of [`Self::PartnerCap`] without the acting-partner scoping, because a
    /// platform grant is not held through anything.
    PlatformCap(Cap),
    /// Platform tier — a global **owner** only (Billing queue, global-admin mgmt).
    GlobalOwnerOnly,
    /// No person, token or staff standing: [`Action::KioskDeviceCall`]. A
    /// device decides it through [`kiosk_device`], never through these facts.
    KioskDevice,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ResourceKind {
    Org,
    Workspace,
    App,
    Thread,
    /// A git namespace, a child of its org.
    Namespace,
    /// A partner org itself — the target of a capability-only console check (one with
    /// no client org yet, e.g. "may this partner create orgs").
    Partner,
    /// Oxy itself — the singleton target of the platform tier. Not org-scoped, and
    /// deliberately parented to nothing, so no org set can ever reach it.
    Platform,
}

/// The resource an action targets. Every resource belongs to an org (an `Org`
/// resource is its own scope); `owner` is set for self-owned resources (threads),
/// enabling the self ring.
#[derive(Clone, Debug)]
pub struct Resource {
    pub kind: ResourceKind,
    pub id: Uuid,
    /// The org the resource belongs to. For an `Org` resource this equals `id`.
    pub org_id: Uuid,
    pub owner: Option<Uuid>,
    /// The partner being ACTED AS, for partner-console decisions. The console is scoped
    /// to one partner by its URL, and that scope is part of the decision: holding a
    /// capability through partner B must not authorize anything while scoped to A.
    /// `None` for every non-partner decision.
    pub partner: Option<Uuid>,
    /// For an `App` resource: the app is restricted to explicitly-listed members
    /// (`apps.visibility = 'members'`). `false` — the default everywhere else —
    /// preserves the historical "any org member" rule, so this can only ever
    /// tighten a specific app and never loosens one.
    pub app_restricted: bool,
    /// For an `App` resource: the workspace the app was published from, when the
    /// call site has the app row in hand ([`Resource::published_from`]). An API
    /// token's ceiling over the app is then its ceiling over **that workspace**
    /// — a grant on another workspace of the org says nothing about this app.
    /// `None` reads the highest ceiling of any grant in the org. Read by nothing
    /// but the token cap, so it can only subtract.
    pub app_workspace: Option<Uuid>,
    /// For an `App` resource: which environment of the app the decision is
    /// about, when the call site says ([`Resource::in_environment`]). `None`
    /// names none. Read by nothing but a sandbox agent token's cover
    /// ([`SandboxAgentReach`]), which is not satisfied by `None` — so it can
    /// only subtract, and every other caller decides the same with or without
    /// it.
    pub environment: Option<EnvFacet>,
}

impl Resource {
    /// An org itself (member management, org settings).
    pub fn org(org_id: Uuid) -> Self {
        Self {
            kind: ResourceKind::Org,
            id: org_id,
            org_id,
            owner: None,
            partner: None,
            app_restricted: false,
            app_workspace: None,
            environment: None,
        }
    }

    /// A workspace, scoped to the org it belongs to (so the org→workspace hierarchy
    /// resolves). Pass the org that owns the workspace as `org_id`.
    pub fn workspace(id: Uuid, org_id: Uuid) -> Self {
        Self {
            kind: ResourceKind::Workspace,
            id,
            org_id,
            owner: None,
            partner: None,
            app_restricted: false,
            app_workspace: None,
            environment: None,
        }
    }

    /// Oxy itself — the singleton the platform tier targets (the admin console, the
    /// Billing queue, global-admin management). It has no org: `org_id` is nil and no
    /// platform ring reads an org set, so nothing tenant-scoped can reach it and it
    /// can't reach anything tenant-scoped.
    pub fn platform() -> Self {
        Self {
            kind: ResourceKind::Platform,
            id: Uuid::nil(),
            org_id: Uuid::nil(),
            owner: None,
            partner: None,
            app_restricted: false,
            app_workspace: None,
            environment: None,
        }
    }

    /// A partner console decision with no client org — "does the partner I am acting as
    /// hold this capability at all" (e.g. create-orgs, view-audit).
    pub fn partner(partner_id: Uuid) -> Self {
        Self {
            kind: ResourceKind::Partner,
            id: partner_id,
            org_id: Uuid::nil(),
            owner: None,
            partner: Some(partner_id),
            app_restricted: false,
            app_workspace: None,
            environment: None,
        }
    }

    /// A client org, reached while ACTING AS `acting_partner`. Both halves matter: the
    /// capability must come from that partner, and the org must be its client.
    pub fn partner_client(client_org_id: Uuid, acting_partner: Uuid) -> Self {
        Self {
            kind: ResourceKind::Org,
            id: client_org_id,
            org_id: client_org_id,
            owner: None,
            partner: Some(acting_partner),
            app_restricted: false,
            app_workspace: None,
            environment: None,
        }
    }

    /// A workspace carrying its creator (`created_by`) as `owner`, for the one ring
    /// that honours a creator claim ([`Action::WorkspaceRename`]). Every other
    /// workspace ring ignores `owner`, so this can't widen them.
    pub fn workspace_with_creator(id: Uuid, org_id: Uuid, created_by: Option<Uuid>) -> Self {
        Self {
            kind: ResourceKind::Workspace,
            id,
            org_id,
            owner: created_by,
            partner: None,
            app_restricted: false,
            app_workspace: None,
            environment: None,
        }
    }

    /// A git namespace carrying its creator as `owner`, scoped to its org — for the
    /// org-admin-or-creator ring.
    pub fn namespace_with_creator(id: Uuid, org_id: Uuid, created_by: Option<Uuid>) -> Self {
        Self {
            kind: ResourceKind::Namespace,
            id,
            org_id,
            owner: created_by,
            partner: None,
            app_restricted: false,
            app_workspace: None,
            environment: None,
        }
    }

    /// A custom app, scoped to its owning org (the app is a child of the org, so
    /// `resource in <org set>` resolves). `id` may be the app/project id.
    ///
    /// Treated as **unrestricted** (`visibility = 'org'`) — the historical rule. Use
    /// [`Resource::app_with_visibility`] where the app row is in hand, so a
    /// restricted app is actually enforced.
    pub fn app(id: Uuid, org_id: Uuid) -> Self {
        Self {
            kind: ResourceKind::App,
            id,
            org_id,
            owner: None,
            partner: None,
            app_restricted: false,
            app_workspace: None,
            environment: None,
        }
    }

    /// A custom app carrying its visibility. `id` MUST be the **app id** (not the
    /// project/workspace id): per-app membership is keyed by it, so passing the
    /// wrong id would silently deny every member of a restricted app.
    pub fn app_with_visibility(id: Uuid, org_id: Uuid, restricted: bool) -> Self {
        Self {
            app_restricted: restricted,
            ..Self::app(id, org_id)
        }
    }

    /// This app, naming the workspace it was published from (`apps.project_id`)
    /// so an API token is capped at its ceiling over that workspace. Use it
    /// wherever the app row is in hand and the decision turns on a role.
    pub fn published_from(mut self, workspace_id: Uuid) -> Self {
        self.app_workspace = Some(workspace_id);
        self
    }

    /// One environment of a custom app: production, staging, a sandbox, or the
    /// act of creating or listing sandboxes. `id` MUST be the **app id**: a
    /// sandbox agent token's grants are keyed by it.
    pub fn app_environment(id: Uuid, org_id: Uuid, facet: EnvFacet) -> Self {
        Self::app(id, org_id).in_environment(facet)
    }

    /// This app resource, naming the environment the decision is about. Use it
    /// wherever a call site knows which environment it is deciding for; one
    /// that does not say is refused for a sandbox agent token and unchanged
    /// for everyone else.
    pub fn in_environment(mut self, facet: EnvFacet) -> Self {
        self.environment = Some(facet);
        self
    }
}

/// A principal's authorization-relevant facts, loaded once per request by the app-side
/// loader. This is the crate's whole input surface: the loader states what is TRUE of
/// the principal, [`allows`] decides what that entitles them to. Keeping those two
/// apart is what lets the model be tested without a database.
///
/// Empty = a plain authenticated user with no org role and no global flag → denied
/// everything (fail closed).
#[derive(Clone, Debug, Default)]
pub struct PrincipalFacts {
    pub user_id: Uuid,
    /// Orgs where the user is **owner**.
    pub owned_orgs: Vec<Uuid>,
    /// Orgs where the user is owner **or** admin.
    pub admin_orgs: Vec<Uuid>,
    /// Every org the user is a member of (any role).
    pub member_orgs: Vec<Uuid>,
    /// Every partner this principal operates, each with its clients and its ceiling.
    ///
    /// This is deliberately NOT flattened into per-capability org sets. Flattening
    /// loses WHICH partner granted a capability, and the partner console is scoped to
    /// one acting partner (`/partners/{id}/...`) — so a flattened model answers "yes"
    /// for partner B's client while you are scoped to A, which is broader than the
    /// shipped check. Keeping the partner is what lets [`allows`] honour that scope.
    /// (The flat shape was a concession to the policy engine's `Set<Org>` attributes;
    /// without it, the model can just be correct.)
    pub partners: Vec<PartnerStanding>,
    /// Workspaces where a per-workspace `workspace_members` override raises the user
    /// to Admin or Owner above their org-derived role. Only the *exceptional* rows —
    /// the org-derived workspace role comes free from the org sets via the hierarchy,
    /// and overrides can only elevate, never downgrade.
    pub ws_admin_override: Vec<Uuid>,
    /// Workspaces an Oxy operator granted this principal the Factory in
    /// (`workspace_factory_grants`). Read by exactly one ring, [`Ring::Factory`], and
    /// only ANDed with membership of the workspace's org. Loaded with the other
    /// workspace facts, so the custom-app data plane's scoped load never pays for it.
    pub factory_workspaces: Vec<Uuid>,
    /// Apps where the principal holds an `app_members` row of ANY role. Read only
    /// by [`Ring::AppAccess`], and only when the app is restricted — so an app
    /// whose visibility is `org` behaves exactly as it did before this existed.
    pub app_memberships: Vec<Uuid>,
    /// Orgs where the principal is an **active frontline worker** — a row in
    /// `org_frontline_members`, which is deliberately NOT an `org_members` row.
    ///
    /// This is the narrowest standing in the model and it must stay that way.
    /// A frontline worker is enrolled by PIN on a shared device; giving them
    /// org membership would hand them Airhouse settings and, through
    /// `EffectiveWorkspaceRole`, Databases and Secrets. So this set appears in
    /// exactly TWO rings — [`Ring::AppAccess`], ANDed with an `app_members` grant
    /// on the app, and [`Ring::WorkspaceData`], ANDed with
    /// [`Self::frontline_workspace_grants`] — and never as a substitute for
    /// `member_orgs`.
    ///
    /// Empty for every principal who signed in with an email address.
    /// See `internal-docs/frontline-identity.md`.
    pub frontline_orgs: Vec<Uuid>,
    /// Workspaces from which an app the principal holds an `app_members` row on was
    /// published. Read by exactly one ring, [`Ring::WorkspaceData`], and only for a
    /// principal in [`Self::frontline_orgs`]: the data plane is keyed by workspace
    /// and a worker's grant by app, and this is the join between them, derived once
    /// by the loader rather than re-decided at the gate.
    ///
    /// Empty for everyone who is not a frontline worker — a member reaches the data
    /// plane through `member_orgs` and never needs it.
    pub frontline_workspace_grants: Vec<Uuid>,
    /// Set when the principal is an org-owned **service account**: the one org
    /// it belongs to, and whether it stands there as an admin. Read from its
    /// `service_accounts` row, which is deliberately NOT an `org_members` row
    /// (API-tokens design §3.3) — the same choice [`Self::frontline_orgs`]
    /// made, for the same reason: membership is enumerated everywhere (seats,
    /// member lists, invitations, app audiences).
    ///
    /// Unlike a frontline worker, a service account *does* stand as a member
    /// (or an admin) of its org in the rings below — that is what it is for.
    /// What it never is:
    ///
    /// - an **owner**: there is no owner standing to load;
    /// - a real officer for billing ([`Ring::OrgAdminStrict`]);
    /// - **staff or a partner**: it has no email to hold either by, and
    ///   [`PrincipalFacts::carries_platform`] / `carries_partner` are false
    ///   for it whatever else these facts say.
    ///
    /// Its token's grants cap it further, per decision, like any token.
    pub service_account: Option<ServiceAccountStanding>,
    /// Apps where the principal's `app_members` row is `role = 'admin'`. A subset
    /// of [`Self::app_memberships`]; gates [`Ring::AppAdmin`].
    pub app_admin_memberships: Vec<Uuid>,
    /// This principal's Oxy-staff standing, if any: a capability ceiling and the orgs
    /// it reaches. `None` = not staff.
    ///
    /// This replaced a bare `is_global_admin: bool`. The boolean was the defect: it
    /// made every staff member identical, so the nine tenant rings that honour an
    /// operator override could not tell an app publisher from someone entitled to
    /// delete the org. Read it through [`PrincipalFacts::platform_grants`], never
    /// directly.
    pub platform: Option<PlatformStanding>,
    /// Oxy's root. Deliberately still a boolean — see
    /// [`PrincipalFacts::platform_grants`].
    pub is_global_owner: bool,
    /// The API token the request arrived with, when it has one that can narrow:
    /// which orgs and workspaces it covers, at what ceiling, and whether the
    /// bearer's platform and partner standing ride along.
    ///
    /// `None` for a browser session **and for a legacy key** — it narrows
    /// nothing, so both decide exactly as they did before tokens had grants.
    /// A fact, not a second principal: [`allows`] reads it to subtract, per
    /// decision, what the token does not cover.
    pub token: Option<TokenReach>,
    /// Set when the principal is a bound frontline **device** calling with its
    /// own device token, not a person ([`kiosk_device`]). [`allows`] asks it
    /// first and decides by it alone: a device holds
    /// [`Action::KioskDeviceCall`] on its granted apps and nothing else,
    /// whatever else these facts say. `None` for every person, token and
    /// staff standing — the loader never sets it; only the device gate does.
    pub kiosk_device: Option<KioskDeviceReach>,
}

/// A service account's standing: its org, and whether it is an admin there.
/// There is no owner variant — a service account is never an owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceAccountStanding {
    pub org_id: Uuid,
    /// `org_role = admin`. `false` = a plain member of the org.
    pub admin: bool,
}

/// One partner the principal operates: its clients, and the ceiling over them.
#[derive(Clone, Debug)]
pub struct PartnerStanding {
    pub partner_id: Uuid,
    /// The client orgs this partner manages. Every operator reaches all of them.
    pub client_orgs: Vec<Uuid>,
    /// What Oxy granted this partner. The operator's authority IS the ceiling.
    pub caps: Vec<Cap>,
}

impl PartnerStanding {
    fn grants(&self, cap: Cap, org_id: Uuid) -> bool {
        self.caps.contains(&cap) && self.client_orgs.contains(&org_id)
    }
}

/// A denied authorization decision. The transport layer decides its HTTP shape (403
/// forbidden, or 404 to hide existence); this crate stays transport-agnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Denied {
    pub action: Action,
}

/// The decision: pure set arithmetic over the facts. **This is the whole model** — every
/// authorization decision in Oxy resolves to one arm of the `match` below, so a rule that
/// is not stated here is not a rule.
///
/// This ran on a policy engine once; the crate header records why it earned nothing.
/// What is left is the same rules in the language the rest of the codebase is written in,
/// with exhaustiveness as the compiler's job: a new [`Action`] with no `Ring`, or a
/// `Ring` with no arm here, fails the build.
pub fn allows(facts: &PrincipalFacts, action: Action, resource: &Resource) -> bool {
    // A frontline device is its own principal, decided by its own reach and
    // nothing else: one action on the apps it was granted. Asked before any
    // other rule, so no fact beside it can widen it.
    if let Some(device) = &facts.kiosk_device {
        return device.allows(action, resource);
    }
    // A token narrows its bearer, and this is where: per decision, because the facts
    // load once per request and the target varies. Outside every grant the token
    // decides as a non-member would — before any other rule, the self rule included.
    // Inside one, `ceiling` caps the role each term below may claim, so a token of
    // ceiling `c` on a principal of role `r` decides as a session of role `min(r, c)`.
    //
    // No token (a browser session, a legacy key) is no cap. This can only subtract.
    //
    // A sandbox agent token is narrower than any grant can say: it covers four
    // actions, two of them only in a sandbox it created. Asked first, and it can
    // only refuse — what it covers is still decided below, for its minter.
    if let Some(sandbox) = facts.token.as_ref().and_then(|t| t.sandbox_agent.as_ref())
        && !sandbox_agent::covers(sandbox, action, resource)
    {
        return false;
    }
    // An app's credential is narrower still: the actions an org admin approved
    // for the app, in that org, and nothing else. Asked here for the same
    // reason, and it too can only refuse.
    if let Some(app) = facts.token.as_ref().and_then(|t| t.app.as_ref())
        && !app.covers(action, resource)
    {
        return false;
    }
    let ceiling = match &facts.token {
        None => RoleCeiling::Owner,
        Some(token) => match token.ceiling_for(resource) {
            Some(ceiling) => ceiling,
            None => return false,
        },
    };
    let at_least = |level: RoleCeiling| ceiling >= level;

    // Self: a thread's owner may READ it. Scoped to BOTH kind and action — unscoped,
    // this would hand the owner of any future owner-bearing resource every action.
    if action == Action::OrgRead
        && resource.kind == ResourceKind::Thread
        && resource.owner == Some(facts.user_id)
    {
        return true;
    }

    // A resource is reached through its org: `Resource::org` sets `org_id == id` and
    // every child carries its parent's, so one containment serves both. `Platform` has
    // a nil org and is therefore in no set — nothing tenant-scoped reaches it.
    let in_org = |set: &[Uuid]| set.contains(&resource.org_id);
    // A service account stands in its ONE org, as a member or an admin, from its own
    // row rather than from `org_members`. The platform's nil org matches no account.
    let account_here = facts
        .service_account
        .filter(|account| account.org_id == resource.org_id);
    // A member of the org: a person in `org_members`, or the org's service account.
    let member_here = in_org(&facts.member_orgs) || account_here.is_some();
    // A PERSON who is an officer of the org, as far as the token's ceiling lets the
    // role reach. Billing asks for exactly this.
    let officer_here = at_least(RoleCeiling::Admin) && in_org(&facts.admin_orgs);
    // An officer, or a service account the org made an admin.
    let admin_here = officer_here
        || (at_least(RoleCeiling::Admin) && account_here.is_some_and(|account| account.admin));
    let owner_here = at_least(RoleCeiling::Owner) && in_org(&facts.owned_orgs);
    // The per-workspace elevation is keyed by the workspace, not its org.
    let elevated_here = at_least(RoleCeiling::Admin)
        && resource.kind == ResourceKind::Workspace
        && facts.ws_admin_override.contains(&resource.id);
    let is_platform = resource.kind == ResourceKind::Platform;

    // Operator reach — staff, and a managing partner — models the SYNTHETIC-OWNER
    // override, which the middleware applies only when the caller is NOT a real member.
    // Unconditional, it out-ranks a real membership and silently promotes an operator
    // who happens to be a plain member of the tenant.
    let not_member = !member_here;

    // Staff reach into a tenant, NAMED BY CAPABILITY. This used to be one boolean
    // (`is_global_admin || is_global_owner`) shared by every ring below, which is why
    // an app publisher could delete an org: `Ring::OwnerOnly` honoured the same term
    // `Ring::AppAdmin` did. Each ring now asks for the capability its own authority is
    // about, so a grant that omits the capability cannot reach the ring at all.
    //
    // `level` is the role the override stands in for IN THIS RING — the synthetic
    // membership is capped by the token's ceiling exactly as a real one is.
    let staff = |cap: Cap, level: RoleCeiling| {
        at_least(level) && not_member && facts.platform_grants(cap, resource.org_id)
    };
    let staff_or_partner = |cap: Cap, level: RoleCeiling| {
        at_least(level)
            && not_member
            && (facts.platform_grants(cap, resource.org_id) || facts.manages(resource.org_id))
    };

    match action.ring() {
        // A device's own act. No fact a person, a token or staff can hold
        // reaches it, so nobody here may.
        Ring::KioskDevice => false,
        // Reading a tenant you don't belong to is the support engineer's power, and it
        // is now a capability an app-only role simply doesn't hold.
        Ring::Read => member_here || staff(Cap::ViewTenants, RoleCeiling::Viewer),
        Ring::MemberStrict => member_here,
        Ring::OrgAdmin => admin_here || staff_or_partner(Cap::ManageMembers, RoleCeiling::Admin),
        // Billing: real owner/admin only — the override is barred and partners don't bill.
        // A PERSON: an admin service account does not open the Stripe portal.
        Ring::OrgAdminStrict => officer_here,
        // Deleting an org, transferring ownership, promoting an owner. A partner assumes
        // Admin, never Owner, so no partner term here.
        //
        // THE headline of the capability split: this arm's staff term used to be the
        // bare global flag, so every Global Admin — including the ones who only ship
        // custom apps — could delete any tenant. It now demands
        // `ManageOrgSettings`, which `PlatformRole::AppOperator` does not grant.
        Ring::OwnerOnly => owner_here || staff(Cap::ManageOrgSettings, RoleCeiling::Owner),
        Ring::OrgAdminOrCreator => {
            admin_here
                // The creator is a plain member managing their own thing: a member's
                // act, so a ceiling below member takes it away.
                || (at_least(RoleCeiling::Member) && resource.owner == Some(facts.user_id))
                || staff_or_partner(Cap::ManageOrgSettings, RoleCeiling::Admin)
        }
        Ring::WorkspaceAdmin => {
            admin_here
                || elevated_here
                || staff_or_partner(Cap::ManageOrgSettings, RoleCeiling::Admin)
        }
        // The Oxy-access switch: a REAL workspace officer; the override is rejected so
        // staff cannot unlock themselves.
        Ring::WorkspaceAdminStrict => admin_here || elevated_here,
        // Member or above — the one ring where a `viewer` ceiling bites in the model
        // itself, because the ring is defined as "not a viewer".
        Ring::WorkspaceEdit => {
            at_least(RoleCeiling::Member)
                && (member_here || staff_or_partner(Cap::ManageOrgSettings, RoleCeiling::Member))
        }
        // A member of the app's org, any Oxy operator, or a develop_apps partner.
        //
        // The operator term is deliberately NOT conditioned on non-membership the way
        // the org rings are: this gate really does grant staff unconditionally, and it
        // is the same answer either way — a staff member of the org already passes on
        // the membership term.
        //
        // The partner term resolves FROM the org, not from a console URL, so it is not
        // scoped to an acting partner. And it is develop_apps, never the coarse managed
        // path: reading an app's data is not managing its lifecycle.
        Ring::AppAccess => {
            // Break-glass regardless of visibility: staff, a develop_apps partner,
            // and any org OFFICER (owner or admin — `admin_orgs` contains owners).
            // An org's own officers are never locked out of its apps.
            // `platform_grants` is called WITHOUT the `not_member` precondition the org
            // rings apply — preserved from the original: this gate really does grant
            // staff unconditionally, and it is the same answer either way, since a
            // staff member of the org already passes on the membership term.
            let unconditional = facts.platform_grants(Cap::DevelopApps, resource.org_id)
                || facts.any_partner_grants(Cap::DevelopApps, resource.org_id)
                || admin_here;
            // A frontline worker reaches an app ONLY through an explicit grant,
            // and only in an org they are actively enrolled in.
            //
            // Note this ignores `app_restricted` entirely: an org-visible app is
            // visible to org MEMBERS, and a frontline worker is deliberately not
            // one. Letting the unrestricted branch fall through to them would
            // hand every worker on a store's roster every app in the tenant the
            // day somebody flips one app to org-wide — which is the opposite of
            // what "frontline" is supposed to mean here.
            let frontline_grant = facts.frontline_orgs.contains(&resource.org_id)
                && facts.app_memberships.contains(&resource.id);
            if frontline_grant {
                return true;
            }
            if resource.app_restricted {
                // Restricted: plain org membership is NOT enough — that is the
                // whole point. A grant (a direct `app_members` row or one reached
                // through an `org_teams` team, either role) is.
                //
                // The grant is ANDed with org membership so it can only ever NARROW
                // the org, never widen it. Without that term a bare grant row let a
                // non-member through this ring while the DATA-plane gate
                // (`check_custom_app_gates`, which requires org membership) still
                // refused — the app's shell would load and every query would 403.
                // Grantees are validated as org members at write time too; this is
                // the enforcement half of the same rule.
                unconditional || (member_here && facts.app_memberships.contains(&resource.id))
            } else {
                // Unrestricted (the default): unchanged — any member of the org.
                unconditional || member_here
            }
        }
        // The workspace-keyed data plane. Same reach as an UNRESTRICTED app —
        // there is no app id on the wire, so nothing here can be restricted —
        // plus the one principal `AppAccess` can only see per app: a frontline
        // worker, admitted to a workspace's data because they hold a grant on an
        // app published from it.
        //
        // The frontline term is ANDed with standing, as everywhere: a grant row
        // outliving a suspension is not access. And the grant fact is keyed by
        // the WORKSPACE the app was published from, not by the org — a worker
        // granted one store's app must not reach every workspace in the tenant.
        Ring::WorkspaceData => {
            facts.platform_grants(Cap::DevelopApps, resource.org_id)
                || facts.any_partner_grants(Cap::DevelopApps, resource.org_id)
                || member_here
                || (in_org(&facts.frontline_orgs)
                    && facts.frontline_workspace_grants.contains(&resource.id))
        }
        // An org officer (owner or admin) administers every app in the org. The
        // `app_members` admin role extends that DOWNWARD to a non-officer — the
        // app's designated admin who isn't org staff (e.g. the warehouse admin) —
        // without granting org-wide billing/member powers. No develop_apps term:
        // building an app is not administering its live privileged surface.
        Ring::AppAdmin => {
            (at_least(RoleCeiling::Admin)
                && facts.platform_grants(Cap::ManageApps, resource.org_id))
                || admin_here
                // The per-app admin role is capped like every other: it is an
                // admin's authority over the app's privileged surface, so a token
                // whose ceiling over the app is below admin does not carry it.
                // Uncapped, a viewer-ceiling token of an app admin read the app's
                // logs and ran its admin-gated functions.
                || (at_least(RoleCeiling::Admin)
                    && facts.app_admin_memberships.contains(&resource.id))
        }
        // Staffing an app — visibility, grants, and the org team roster that feeds
        // them. An org officer, Oxy staff, or a `manage_apps` partner.
        //
        // `manage_apps` and NOT `develop_apps`: naming an audience is lifecycle, the
        // same class as publish/unpublish. The two capabilities stay split in the
        // direction that matters — this ring lets a partner decide who sees an app
        // WITHOUT letting it read the app's data, which `Ring::AppAccess` still gates
        // on `develop_apps` separately.
        //
        // No `app_admin_memberships` term: an app admin runs the app's privileged
        // surface, but deciding who reaches the app is the org's call, not the app's.
        // Otherwise an app admin could grant themselves a second app admin and the
        // org would have no way to see it coming.
        Ring::AppGrant => {
            admin_here
                || (at_least(RoleCeiling::Admin)
                    && (facts.platform_grants(Cap::ManageApps, resource.org_id)
                        || facts.any_partner_grants(Cap::ManageApps, resource.org_id)))
        }
        // Staff work inside one tenant: the grant must name the capability AND reach
        // this org. A TENANT resource only — the platform singleton's nil org would
        // satisfy an all-scope grant and turn this into a console door, and a
        // platform surface is `PlatformCap`'s to gate.
        //
        // A staff tool changes the tenant it is used in, so a token needs an admin
        // ceiling there to carry it.
        Ring::StaffReach(cap) => {
            !is_platform
                && at_least(RoleCeiling::Admin)
                && facts.platform_grants(cap, resource.org_id)
        }
        // The platform checker, one environment per ring (`app_check`).
        Ring::StagingCheck(cap) => {
            app_check::checker_on(facts, resource, cap, EnvFacet::Staging, ceiling)
        }
        Ring::ProductionCheck(cap) => {
            app_check::checker_on(facts, resource, cap, EnvFacet::Production, ceiling)
        }
        // Promoting past the checks. `officer_here` is a PERSON who is an owner or
        // admin of the org at an admin ceiling, so the org's service account (and a
        // CI run token, which acts as one) never holds it. The staff term is the
        // operator override with the capability a promote needs: not a member, the
        // grant reaching this org. No partner term and no `app_members` term.
        Ring::PromoteOverride => app_check::promote_override(
            resource,
            officer_here,
            staff(Cap::ManageApps, RoleCeiling::Admin),
        ),
        // The Factory: staff reach into this org, an owner or admin of this org, or a
        // member Oxy granted THIS workspace to. Authoring writes the tenant's
        // workspace, so the token ceiling is the member's — the lowest that edits a
        // workspace at all.
        //
        // The staff term is `StaffReach(OperatePlatform)` to the letter: no membership
        // condition, scope consulted, and an admin ceiling, because a staff tool
        // changes the tenant it is used in. The officer term is `officer_here`: a PERSON
        // whose `org_members` role is owner or admin, as far as the token's ceiling
        // lets that role reach (an admin ceiling), so an admin service account and a
        // member-ceiling token do not carry it (decided 2026-10-27). The grant term is
        // ANDed with membership, so a row left behind by a removed member opens
        // nothing, and it is read only against a WORKSPACE resource — an org or the
        // platform singleton names no workspace a grant could be for. A partner's
        // assume session, a plain org member without a grant, and a workspace owner or
        // admin by that workspace role alone reach it by none of these.
        Ring::Factory => {
            !is_platform
                && ((at_least(RoleCeiling::Admin)
                    && facts.platform_grants(Cap::OperatePlatform, resource.org_id))
                    || officer_here
                    || (at_least(RoleCeiling::Member)
                        && resource.kind == ResourceKind::Workspace
                        && member_here
                        && facts.factory_workspaces.contains(&resource.id)))
        }
        // Checking a branch compiles. A person keeps exactly the two doors the routes
        // had (the Factory, then the editor guard), asked of this same model. The one
        // addition is the org's own service account acting through a CI run token, at
        // whatever ceiling the token reaches the workspace with — `viewer` included,
        // which is the point: the CI gate needs this and no editor standing. The
        // account term is keyed on the token fact AND the account's own org, so the
        // account's long-lived token, another org's account and a person holding a
        // CI-shaped fact by mistake all fall to the person term.
        Ring::CompileCheck => {
            let person = allows(facts, Action::FactoryUse, resource)
                && allows(facts, Action::WorkspaceEdit, resource);
            let ci_account = resource.kind == ResourceKind::Workspace
                && at_least(RoleCeiling::Viewer)
                && account_here.is_some()
                && facts.token.as_ref().is_some_and(|token| token.ci_run);
            person || ci_account
        }
        // The console IS scoped: the capability must come from the partner being acted
        // as. Operating a partner that grants `cap` over some other client authorizes
        // nothing here — that scope is what a flattened model silently dropped.
        //
        // A token must carry partner standing to hold any of it, and — a partner
        // acting in a client is an admin there — an admin ceiling over the client.
        Ring::PartnerCap(cap) => match resource.partner {
            None => false, // a partner decision must name the partner it is acting as
            Some(acting) => {
                facts.carries_partner()
                    && at_least(RoleCeiling::Admin)
                    && facts.partners.iter().any(|p| {
                        p.partner_id == acting
                            && p.caps.contains(&cap)
                            && (resource.kind == ResourceKind::Partner
                                || p.client_orgs.contains(&resource.org_id))
                    })
            }
        },
        // The platform tier reads ONLY platform standing and is pinned to the Platform
        // singleton: no tenant standing reaches an operator surface, and no platform
        // action can be asked of a tenant resource.
        //
        // Neither arm consults SCOPE — `Resource::platform()` has a nil org, so there
        // is nothing to check it against. A scoped operator therefore passes the door
        // and the handler narrows the rows (`PrincipalFacts::platform_scope`). That
        // split is deliberate and is the one thing to get right when adding a surface:
        // capabilities gate verbs, scope filters rows.
        // The platform checker is staff for one action and holds no console section.
        Ring::PlatformAny => is_platform && facts.is_console_staff(),
        Ring::PlatformCap(cap) => is_platform && facts.platform_holds(cap),
        Ring::GlobalOwnerOnly => is_platform && facts.is_root(),
    }
}

/// Enforce: `Ok(())` on allow, [`Denied`] on deny. The **end state** — the model is the
/// sole authority, with no legacy term beside it. Reach for this only where a call site
/// has no shipped check to difference against (a new surface), or where its legacy check
/// has been retired. Everywhere else, [`enforce`] keeps the old verdict as a fail-safe.
/// The caller maps [`Denied`] to its HTTP status (403 by default).
pub fn require(facts: &PrincipalFacts, action: Action, resource: &Resource) -> Result<(), Denied> {
    if allows(facts, action, resource) {
        Ok(())
    } else {
        Err(Denied { action })
    }
}

/// **The normal entry point.** The decision is `existing_allow && allows(..)`. The model
/// is binding — a deny here is a real 403 — but it sits beside the check it replaced
/// rather than on top of it.
///
/// The conjunction is deliberate and is the whole safety property: the model can only
/// ever REMOVE access the existing check already granted, so a mis-modeled ring **cannot
/// open a hole** (no cross-tenant grant is reachable through here). The residual failure
/// mode is a wrong DENY, which is loud (an immediate 403), attributable (a WARN naming
/// the label), and revertible in one line.
///
/// `existing_allow` is not ceremony — it is the **oracle**. It is the shipped check the
/// differential tests difference the model against, which is what caught every real bug
/// in this model. Passing a hand-waved `true` here silently converts a fail-safe into a
/// bare `allows` and throws that away.
///
/// This is a migration step. When a ring's legacy term is retired, call [`require`]
/// instead and delete the old branch.
pub fn enforce(
    label: &str,
    facts: &PrincipalFacts,
    action: Action,
    resource: &Resource,
    existing_allow: bool,
) -> bool {
    let unified_allow = allows(facts, action, resource);
    if unified_allow != existing_allow {
        // Enforcing, so this is not a curiosity: where the legacy check allowed and
        // the model denies, a real request just took a 403 attributable to this label.
        tracing::warn!(
            target: "authz",
            label,
            action = action.as_str(),
            user = %facts.user_id,
            org = %resource.org_id,
            unified_allow,
            existing_allow,
            newly_denied = existing_allow && !unified_allow,
            "authz disagreement — the unified model diverged from the legacy check; \
             the conjunction denies. Investigate the ring."
        );
    }
    // Can only subtract. A hole is unreachable; a wrong deny is visible above.
    existing_allow && unified_allow
}

/// **Authoritative mode.** The model DECIDES; the legacy verdict is kept only as an
/// OBSERVER. The inverse of [`enforce`]: the model's verdict is returned, and
/// `legacy_observed` is compared to it purely to keep the disagreement signal alive.
///
/// This drops the fail-safe conjunction, so a mis-modeled ring CAN open a hole — the one
/// failure [`enforce`] makes unreachable. Use it only where differential tests prove the
/// ring matches its oracle across the scenario space, and prefer it over [`require`] only
/// when you still want the legacy signal on real traffic.
///
/// **Currently unwired**, deliberately: no call site has passed a seeded-database
/// differential run yet, and dropping a fail-safe on the strength of hand-built facts
/// would be trusting an assumption about the loader rather than the loader.
///
/// When the observer is no longer wanted, call [`require`] — the legacy branch is then
/// dead and can be deleted.
pub fn authorize(
    label: &str,
    facts: &PrincipalFacts,
    action: Action,
    resource: &Resource,
    legacy_observed: bool,
) -> bool {
    let unified_allow = allows(facts, action, resource);
    if unified_allow != legacy_observed {
        tracing::warn!(
            target: "authz",
            label,
            action = action.as_str(),
            user = %facts.user_id,
            org = %resource.org_id,
            unified_allow,
            legacy_observed,
            authority = "unified",
            "authz disagreement — the unified model decided; the legacy check would have \
             differed. The model's answer stands; investigate the ring."
        );
    }
    unified_allow
}

#[cfg(test)]
mod policy_tests {
    use super::*;

    pub(super) fn org() -> Uuid {
        Uuid::from_u128(1)
    }
    fn other_org() -> Uuid {
        Uuid::from_u128(2)
    }
    fn user() -> Uuid {
        Uuid::from_u128(100)
    }

    /// A partner standing: `p(client, &[caps])` — operated partner id defaults to
    /// `partner_org()` unless given.
    fn standing(partner_id: Uuid, client: Uuid, caps: &[Cap]) -> PartnerStanding {
        PartnerStanding {
            partner_id,
            client_orgs: vec![client],
            caps: caps.to_vec(),
        }
    }
    fn partner_org() -> Uuid {
        Uuid::from_u128(900)
    }

    pub(super) fn facts() -> PrincipalFacts {
        PrincipalFacts {
            user_id: user(),
            ..Default::default()
        }
    }

    /// An unscoped Global Admin — the standing that replaced `is_global_admin: true`.
    /// Every assertion written against the old boolean holds unchanged against this,
    /// which is the property that makes the capability split non-breaking.
    pub(super) fn global_admin_standing() -> Option<PlatformStanding> {
        Some(PlatformStanding::from_role(
            PlatformRole::GlobalAdmin,
            Scope::All,
        ))
    }

    /// An App Operator: `{ManageApps, DevelopApps}` and nothing else.
    fn app_operator_standing(scope: Scope) -> Option<PlatformStanding> {
        Some(PlatformStanding::from_role(
            PlatformRole::AppOperator,
            scope,
        ))
    }

    /// A non-production environment is staff-only: every tenant standing that
    /// reaches the app's production surface is refused, and a staff grant counts
    /// only inside its scope and only if it carries `develop_apps`.
    #[test]
    fn only_staff_reaching_the_org_with_develop_apps_open_a_non_production_environment() {
        let app = Resource::app(Uuid::from_u128(77), org());
        let yes = |f: PrincipalFacts| allows(&f, Action::AppNonProduction, &app);

        assert!(yes(PrincipalFacts {
            platform: app_operator_standing(Scope::Orgs(vec![org()])),
            ..facts()
        }));
        assert!(yes(PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        }));
        assert!(yes(PrincipalFacts {
            is_global_owner: true,
            ..facts()
        }));
        assert!(
            yes(PrincipalFacts {
                platform: app_operator_standing(Scope::All),
                member_orgs: vec![org()],
                ..facts()
            }),
            "a staffer who is also a member is still staff here"
        );

        assert!(
            !yes(PrincipalFacts {
                platform: app_operator_standing(Scope::Orgs(vec![other_org()])),
                ..facts()
            }),
            "a grant scoped to another org does not reach this one"
        );
        assert!(
            !yes(PrincipalFacts {
                platform: Some(PlatformStanding {
                    role: PlatformRole::AppOperator,
                    caps: vec![Cap::ManageApps, Cap::ViewTenants],
                    scope: Scope::All,
                }),
                ..facts()
            }),
            "staff without develop_apps"
        );
        assert!(
            !yes(PrincipalFacts {
                owned_orgs: vec![org()],
                admin_orgs: vec![org()],
                member_orgs: vec![org()],
                ..facts()
            }),
            "an org owner does not open unreleased builds"
        );
        assert!(
            !yes(PrincipalFacts {
                member_orgs: vec![org()],
                app_admin_memberships: vec![app.id],
                ..facts()
            }),
            "nor does an app admin"
        );
        assert!(
            !yes(PrincipalFacts {
                partners: vec![standing(partner_org(), org(), &[Cap::DevelopApps])],
                ..facts()
            }),
            "nor a develop_apps partner"
        );
        assert!(
            !allows(
                &PrincipalFacts {
                    platform: global_admin_standing(),
                    ..facts()
                },
                Action::AppNonProduction,
                &Resource::platform()
            ),
            "never asked of the platform singleton"
        );
    }

    /// Airhouse provisioning rides `OperatePlatform`, so it must answer exactly
    /// as the action it shares that ring with — a divergence would mean a grant
    /// that operates the platform but cannot provision a warehouse, which
    /// nothing in the product describes.
    #[test]
    fn airhouse_provisioning_answers_as_platform_operate_does() {
        for f in [
            PrincipalFacts {
                platform: global_admin_standing(),
                ..facts()
            },
            PrincipalFacts {
                platform: app_operator_standing(Scope::All),
                ..facts()
            },
            PrincipalFacts {
                owned_orgs: vec![org()],
                ..facts()
            },
            facts(),
        ] {
            assert_eq!(
                allows(&f, Action::PlatformAirhouse, &Resource::platform()),
                allows(&f, Action::PlatformOperate, &Resource::platform()),
                "airhouse must not diverge from the ring it rides"
            );
        }
    }

    #[test]
    fn org_admin_may_manage_members() {
        let f = PrincipalFacts {
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        assert!(allows(&f, Action::MemberSetRole, &Resource::org(org())));
        assert!(allows(&f, Action::OrgRead, &Resource::org(org())));
    }

    #[test]
    fn global_flags_must_not_grant_over_a_real_membership() {
        // An Oxy staffer who is ALSO a plain member of a customer org. The legacy
        // guard denies: org_context hands them their REAL row (role = Member,
        // is_global_override = false), so `matches!(role, Owner|Admin)` is false.
        //
        // The global flags model the SYNTHETIC-OWNER override path — which only
        // applies when the operator is NOT a real member. As unconditional facts they
        // would fire here too and hand a plain member org-admin: a privilege
        // escalation, live the moment the legacy term is dropped.
        let staffer_who_is_a_plain_member = PrincipalFacts {
            member_orgs: vec![org()],
            platform: global_admin_standing(),
            ..facts()
        };
        assert!(!allows(
            &staffer_who_is_a_plain_member,
            Action::MemberSetRole,
            &Resource::org(org())
        ));
        // Same for a global owner.
        let owner_who_is_a_plain_member = PrincipalFacts {
            member_orgs: vec![org()],
            is_global_owner: true,
            ..facts()
        };
        assert!(!allows(
            &owner_who_is_a_plain_member,
            Action::MemberSetRole,
            &Resource::org(org())
        ));
        // The override path itself must still work: NOT a real member -> the operator
        // reaches in (org_context synthesizes Owner, and the legacy check agrees).
        let staffer_not_a_member = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        assert!(allows(
            &staffer_not_a_member,
            Action::MemberSetRole,
            &Resource::org(org())
        ));
    }

    #[test]
    fn plain_member_reads_but_cannot_manage() {
        let f = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        assert!(allows(&f, Action::OrgRead, &Resource::org(org())));
        assert!(!allows(&f, Action::MemberSetRole, &Resource::org(org())));
        assert!(!allows(&f, Action::OrgBilling, &Resource::org(org())));
    }

    #[test]
    fn billing_admits_real_owner_and_admin_but_not_override_or_partner() {
        // OrgAdminStrict: a REAL owner or admin bills; the cross-tenant global
        // override and partners do not.
        let real_owner = PrincipalFacts {
            owned_orgs: vec![org()],
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        let real_admin = PrincipalFacts {
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        // A global operator who is NOT a real member reaches the org only via the
        // synthetic-Owner override, which billing rejects.
        let global_only = PrincipalFacts {
            platform: global_admin_standing(),
            is_global_owner: true,
            ..facts()
        };
        let partner = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &Cap::ALL)],
            ..facts()
        };
        assert!(allows(
            &real_owner,
            Action::OrgBilling,
            &Resource::org(org())
        ));
        assert!(allows(
            &real_admin,
            Action::OrgBilling,
            &Resource::org(org())
        ));
        assert!(!allows(
            &global_only,
            Action::OrgBilling,
            &Resource::org(org())
        ));
        assert!(!allows(&partner, Action::OrgBilling, &Resource::org(org())));
    }

    #[test]
    fn partner_may_manage_a_managed_org() {
        let f = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &Cap::ALL)],
            ..facts()
        };
        assert!(allows(&f, Action::MemberSetRole, &Resource::org(org())));
        // ...but not billing (partner ceiling doesn't reach OrgAdminStrict).
        assert!(!allows(&f, Action::OrgBilling, &Resource::org(org())));
    }

    #[test]
    fn global_reaches_member_mgmt_via_override_but_not_billing() {
        let ga = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        let go = PrincipalFacts {
            is_global_owner: true,
            ..facts()
        };
        // Member management honors the cross-tenant override — both globals pass.
        assert!(allows(&ga, Action::MemberSetRole, &Resource::org(org())));
        assert!(allows(&go, Action::MemberSetRole, &Resource::org(org())));
        // Billing (OrgAdminStrict) rejects the override — neither global reaches it.
        assert!(!allows(&ga, Action::OrgBilling, &Resource::org(org())));
        assert!(!allows(&go, Action::OrgBilling, &Resource::org(org())));
    }

    #[test]
    fn wrong_org_and_outsider_are_denied() {
        // Admin of a DIFFERENT org.
        let elsewhere = PrincipalFacts {
            admin_orgs: vec![other_org()],
            member_orgs: vec![other_org()],
            ..facts()
        };
        assert!(!allows(
            &elsewhere,
            Action::MemberSetRole,
            &Resource::org(org())
        ));
        assert!(!allows(&elsewhere, Action::OrgRead, &Resource::org(org())));
        // A plain authenticated user with no facts.
        assert!(!allows(&facts(), Action::OrgRead, &Resource::org(org())));
    }

    #[test]
    fn self_owned_resource_is_reachable_by_its_owner() {
        let f = facts();
        let thread = Resource {
            kind: ResourceKind::Thread,
            id: Uuid::from_u128(500),
            org_id: org(),
            owner: Some(user()),
            partner: None,
            app_restricted: false,
            app_workspace: None,
            environment: None,
        };
        assert!(allows(&f, Action::OrgRead, &thread));
        // A different user does not own it.
        let other = PrincipalFacts {
            user_id: Uuid::from_u128(101),
            ..Default::default()
        };
        assert!(!allows(&other, Action::OrgRead, &thread));
    }

    #[test]
    fn self_rule_grants_only_reads_and_only_to_owner_bearing_threads() {
        // Pins the scope of the self rule, so a future owner-bearing resource (or a
        // privileged action on an owned thread) can never ride it into an allow once
        // rings flip to enforce.
        let f = facts();
        let thread = Resource {
            kind: ResourceKind::Thread,
            id: Uuid::from_u128(500),
            org_id: org(),
            owner: Some(user()),
            partner: None,
            app_restricted: false,
            app_workspace: None,
            environment: None,
        };
        // Owning a thread grants the read...
        assert!(allows(&f, Action::OrgRead, &thread));
        // ...and NEVER a privileged action, even on the resource you own.
        assert!(!allows(&f, Action::OrgBilling, &thread));
        assert!(!allows(&f, Action::MemberSetRole, &thread));
        assert!(!allows(&f, Action::WorkspaceManage, &thread));
        assert!(!allows(&f, Action::OrgOwnerManage, &thread));

        // An owner-bearing resource of a DIFFERENT kind gets no self grant at all —
        // this is the case that would otherwise become a hole.
        let owned_workspace = Resource {
            kind: ResourceKind::Workspace,
            id: Uuid::from_u128(701),
            org_id: org(),
            owner: Some(user()),
            partner: None,
            app_restricted: false,
            app_workspace: None,
            environment: None,
        };
        assert!(!allows(&f, Action::OrgRead, &owned_workspace));
        assert!(!allows(&f, Action::WorkspaceManage, &owned_workspace));
        assert!(!allows(&f, Action::WorkspaceEdit, &owned_workspace));
    }

    #[test]
    fn workspace_manage_needs_admin_or_per_workspace_override() {
        let ws = Uuid::from_u128(700);
        let r = Resource::workspace(ws, org());
        // Org owner/admin govern the workspace through the org hierarchy.
        let org_admin = PrincipalFacts {
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        assert!(allows(&org_admin, Action::WorkspaceManage, &r));
        // A plain org member does NOT manage it...
        let member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        assert!(!allows(&member, Action::WorkspaceManage, &r));
        // ...unless a per-workspace override elevates them on THIS workspace.
        let elevated = PrincipalFacts {
            member_orgs: vec![org()],
            ws_admin_override: vec![ws],
            ..facts()
        };
        assert!(allows(&elevated, Action::WorkspaceManage, &r));
        // An override on a different workspace doesn't help.
        let elsewhere = PrincipalFacts {
            member_orgs: vec![org()],
            ws_admin_override: vec![Uuid::from_u128(701)],
            ..facts()
        };
        assert!(!allows(&elsewhere, Action::WorkspaceManage, &r));
        // A managing partner (assumes Admin) reaches it.
        let partner = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &Cap::ALL)],
            ..facts()
        };
        assert!(allows(&partner, Action::WorkspaceManage, &r));
    }

    /// Abort runs `lever.off` at every treated unit, so it rides the ring that
    /// gates running a stored automation by hand (schedule Run-now,
    /// `WorkspaceAdmin`). Asserted as "same answer as WorkspaceManage" for
    /// every caller shape that test enumerates, so a later move of either
    /// action to another ring shows up here.
    #[test]
    fn experiment_abort_is_the_workspace_admin_ring() {
        let ws = Uuid::from_u128(700);
        let r = Resource::workspace(ws, org());
        let shapes = [
            PrincipalFacts {
                admin_orgs: vec![org()],
                member_orgs: vec![org()],
                ..facts()
            },
            PrincipalFacts {
                member_orgs: vec![org()],
                ..facts()
            },
            PrincipalFacts {
                member_orgs: vec![org()],
                ws_admin_override: vec![ws],
                ..facts()
            },
            PrincipalFacts {
                member_orgs: vec![org()],
                ws_admin_override: vec![Uuid::from_u128(701)],
                ..facts()
            },
            PrincipalFacts {
                partners: vec![standing(partner_org(), org(), &Cap::ALL)],
                ..facts()
            },
            facts(),
        ];
        for f in &shapes {
            assert_eq!(
                allows(f, Action::ExperimentAbort, &r),
                allows(f, Action::WorkspaceManage, &r),
                "{f:?}"
            );
        }
        assert!(
            !allows(&shapes[1], Action::ExperimentAbort, &r),
            "a plain member cannot abort"
        );
        assert!(
            allows(&shapes[0], Action::ExperimentAbort, &r),
            "an org admin can"
        );
        assert_eq!(Action::ExperimentAbort.as_str(), "experiment_abort");
    }

    #[test]
    fn workspace_edit_is_any_member_partner_or_global() {
        let ws = Uuid::from_u128(700);
        let r = Resource::workspace(ws, org());
        let member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        let partner = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &Cap::ALL)],
            ..facts()
        };
        let global = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        let outsider = PrincipalFacts {
            member_orgs: vec![other_org()],
            ..facts()
        };
        assert!(allows(&member, Action::WorkspaceEdit, &r));
        assert!(allows(&partner, Action::WorkspaceEdit, &r));
        assert!(allows(&global, Action::WorkspaceEdit, &r));
        assert!(!allows(&outsider, Action::WorkspaceEdit, &r));
    }

    #[test]
    fn experiment_price_shares_the_workspace_edit_ring() {
        // Pricing is a contributor act — warehouse queries and a log row, no
        // file edit, no lever moved. It reuses the ring; a synonym would let
        // the two drift.
        let r = Resource::workspace(Uuid::from_u128(700), org());
        let member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        let outsider = PrincipalFacts {
            member_orgs: vec![other_org()],
            ..facts()
        };
        let global = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        for who in [&member, &outsider, &global, &facts()] {
            assert_eq!(
                allows(who, Action::ExperimentPrice, &r),
                allows(who, Action::WorkspaceEdit, &r)
            );
        }
        assert!(allows(&member, Action::ExperimentPrice, &r));
        assert!(!allows(&outsider, Action::ExperimentPrice, &r));
        assert!(
            !allows(&facts(), Action::ExperimentPrice, &r),
            "fail closed"
        );
    }

    #[test]
    fn experiment_author_and_register_share_the_price_and_abort_rings() {
        let r = Resource::workspace(Uuid::from_u128(700), org());
        let member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        let admin = PrincipalFacts {
            member_orgs: vec![org()],
            ws_admin_override: vec![Uuid::from_u128(700)],
            ..facts()
        };
        for who in [&member, &admin, &facts()] {
            assert_eq!(
                allows(who, Action::ExperimentAuthor, &r),
                allows(who, Action::ExperimentPrice, &r)
            );
            assert_eq!(
                allows(who, Action::ExperimentRegister, &r),
                allows(who, Action::ExperimentAbort, &r)
            );
        }
        assert!(allows(&member, Action::ExperimentAuthor, &r));
        assert!(
            !allows(&facts(), Action::ExperimentAuthor, &r),
            "fail closed"
        );
        assert_eq!(Action::ExperimentAuthor.as_str(), "experiment_author");
        assert_eq!(Action::ExperimentRegister.as_str(), "experiment_register");
    }

    #[test]
    fn experiment_apply_write_back_sits_on_the_workspace_edit_ring() {
        assert_eq!(
            Action::ExperimentApplyWriteBack.ring(),
            Action::WorkspaceEdit.ring()
        );
        let r = Resource::workspace(Uuid::from_u128(77), org());
        let member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        assert!(allows(&member, Action::ExperimentApplyWriteBack, &r));
        assert!(
            !allows(&facts(), Action::ExperimentApplyWriteBack, &r),
            "no facts, no access"
        );
    }

    #[test]
    fn owner_only_is_real_owner_or_global_not_admin_or_partner() {
        let r = Resource::org(org());
        let owner = PrincipalFacts {
            owned_orgs: vec![org()],
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        // A real admin is NOT an owner.
        let admin = PrincipalFacts {
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        // A partner assumes Admin, never Owner.
        let partner = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &Cap::ALL)],
            ..facts()
        };
        // A global operator reaches in as the synthetic Owner.
        let global = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        assert!(allows(&owner, Action::OrgOwnerManage, &r));
        assert!(!allows(&admin, Action::OrgOwnerManage, &r));
        assert!(!allows(&partner, Action::OrgOwnerManage, &r));
        assert!(allows(&global, Action::OrgOwnerManage, &r));
    }

    #[test]
    fn member_strict_is_real_member_only_no_global_or_partner() {
        let r = Resource::org(org());
        let member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        // A global operator with no real membership must NOT get a member-strict read
        // (billing-status/checkout must not leak cross-tenant).
        let global = PrincipalFacts {
            platform: global_admin_standing(),
            is_global_owner: true,
            ..facts()
        };
        let partner = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &Cap::ALL)],
            ..facts()
        };
        assert!(allows(&member, Action::OrgReadStrict, &r));
        assert!(!allows(&global, Action::OrgReadStrict, &r));
        assert!(!allows(&partner, Action::OrgReadStrict, &r));
    }

    #[test]
    fn app_access_is_member_global_admin_or_develop_apps_partner() {
        let app = Resource::app(Uuid::from_u128(900), org());
        // A real member of the app's org.
        let member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        // An Oxy global admin.
        let ga = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        // A partner whose ceiling grants develop_apps over the org.
        let dev_partner = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &[Cap::DevelopApps])],
            ..facts()
        };
        assert!(allows(&member, Action::AppAccess, &app));
        assert!(allows(&ga, Action::AppAccess, &app));
        assert!(allows(&dev_partner, Action::AppAccess, &app));
        // A managing partner WITHOUT develop_apps must NOT reach the data plane — that
        // is the manage_apps vs develop_apps split.
        let manage_only = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &[Cap::ManageApps])],
            ..facts()
        };
        assert!(!allows(&manage_only, Action::AppAccess, &app));
        // A global owner reaches it too: both operator tiers reach every custom-app
        // surface. This used to be admin-only, so an owner not in `app_admins` could
        // PUBLISH an app but not VIEW one.
        let go = PrincipalFacts {
            is_global_owner: true,
            ..facts()
        };
        assert!(allows(&go, Action::AppAccess, &app));
        // A plain outsider is denied.
        assert!(!allows(&facts(), Action::AppAccess, &app));
    }

    #[test]
    fn restricted_app_drops_plain_org_membership_but_keeps_break_glass() {
        let app_id = Uuid::from_u128(950);
        let open = Resource::app_with_visibility(app_id, org(), false);
        let restricted = Resource::app_with_visibility(app_id, org(), true);

        // A plain org member: reaches an open app, DENIED a restricted one. This
        // is the subtraction the whole feature exists for.
        let member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        assert!(allows(&member, Action::AppAccess, &open));
        assert!(!allows(&member, Action::AppAccess, &restricted));

        // The same member WITH an app_members row reaches it (either role).
        let app_member = PrincipalFacts {
            member_orgs: vec![org()],
            app_memberships: vec![app_id],
            ..facts()
        };
        assert!(allows(&app_member, Action::AppAccess, &restricted));

        // A membership in a DIFFERENT app doesn't help.
        let elsewhere = PrincipalFacts {
            member_orgs: vec![org()],
            app_memberships: vec![Uuid::from_u128(951)],
            ..facts()
        };
        assert!(!allows(&elsewhere, Action::AppAccess, &restricted));

        // Break-glass: an org officer (owner OR admin) and Oxy staff still reach a
        // restricted app, so an org can't lock itself (or support) out of its app.
        let owner = PrincipalFacts {
            owned_orgs: vec![org()],
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        let org_admin = PrincipalFacts {
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        let staff = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        assert!(allows(&owner, Action::AppAccess, &restricted));
        assert!(allows(&org_admin, Action::AppAccess, &open));
        assert!(allows(&org_admin, Action::AppAccess, &restricted));
        assert!(allows(&staff, Action::AppAccess, &restricted));

        // A develop_apps partner keeps its data-plane reach.
        let dev_partner = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &[Cap::DevelopApps])],
            ..facts()
        };
        assert!(allows(&dev_partner, Action::AppAccess, &restricted));

        // An outsider is denied either way.
        let outsider = PrincipalFacts {
            member_orgs: vec![other_org()],
            ..facts()
        };
        assert!(!allows(&outsider, Action::AppAccess, &open));
        assert!(!allows(&outsider, Action::AppAccess, &restricted));
    }

    #[test]
    fn app_admin_is_an_org_officer_the_app_admin_role_or_staff() {
        let app_id = Uuid::from_u128(960);
        let app = Resource::app_with_visibility(app_id, org(), false);

        // The feature's reason to exist: an app admin who is only a plain org
        // member — admin rights extended DOWNWARD to a non-officer.
        let app_admin = PrincipalFacts {
            member_orgs: vec![org()],
            app_memberships: vec![app_id],
            app_admin_memberships: vec![app_id],
            ..facts()
        };
        assert!(allows(&app_admin, Action::AppAdmin, &app));

        // A non-admin app member reaches the app but NOT its privileged surface.
        let app_member = PrincipalFacts {
            member_orgs: vec![org()],
            app_memberships: vec![app_id],
            ..facts()
        };
        assert!(allows(&app_member, Action::AppAccess, &app));
        assert!(!allows(&app_member, Action::AppAdmin, &app));

        // Any org officer (owner OR admin) administers every app in the org, and
        // staff are break-glass.
        let owner = PrincipalFacts {
            owned_orgs: vec![org()],
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        let org_admin = PrincipalFacts {
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        let staff = PrincipalFacts {
            is_global_owner: true,
            ..facts()
        };
        assert!(allows(&owner, Action::AppAdmin, &app));
        assert!(allows(&org_admin, Action::AppAdmin, &app));
        assert!(allows(&staff, Action::AppAdmin, &app));

        // But a plain org MEMBER (no app-admin row) does not administer it — the
        // line is at officer, not member.
        let plain_member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        assert!(!allows(&plain_member, Action::AppAdmin, &app));

        // Admin of a DIFFERENT app grants nothing here.
        let other_app_admin = PrincipalFacts {
            member_orgs: vec![org()],
            app_admin_memberships: vec![Uuid::from_u128(961)],
            ..facts()
        };
        assert!(!allows(&other_app_admin, Action::AppAdmin, &app));

        // A develop_apps partner builds the app but does not administer it.
        let dev_partner = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &Cap::ALL)],
            ..facts()
        };
        assert!(!allows(&dev_partner, Action::AppAdmin, &app));

        // A plain member and an outsider hold nothing.
        assert!(!allows(&facts(), Action::AppAdmin, &app));
    }

    #[test]
    fn restricted_grant_is_a_filter_on_the_org_not_a_way_into_it() {
        // A grant NARROWS an org; it never widens one. Before the org-membership
        // term, a bare `app_memberships` entry passed this ring while the data-plane
        // gate (which requires org membership) still refused — the app shell loaded
        // and every query 403'd. Grantees are validated as org members at write
        // time; this is the enforcement half of that rule.
        let app_id = Uuid::from_u128(980);
        let restricted = Resource::app_with_visibility(app_id, org(), true);

        let granted_outsider = PrincipalFacts {
            app_memberships: vec![app_id],
            ..facts() // note: NO member_orgs
        };
        assert!(!allows(&granted_outsider, Action::AppAccess, &restricted));

        // The same grant, held by a real org member, does reach it.
        let granted_member = PrincipalFacts {
            member_orgs: vec![org()],
            app_memberships: vec![app_id],
            ..facts()
        };
        assert!(allows(&granted_member, Action::AppAccess, &restricted));

        // Membership of a DIFFERENT org doesn't satisfy the new term either.
        let wrong_org = PrincipalFacts {
            member_orgs: vec![Uuid::from_u128(981)],
            app_memberships: vec![app_id],
            ..facts()
        };
        assert!(!allows(&wrong_org, Action::AppAccess, &restricted));
    }

    #[test]
    fn shaping_the_org_is_the_same_authority_as_staffing_it() {
        // Locations and tenant-defined roles land on `Ring::OrgAdmin` — the
        // same ring as member management — rather than getting one of their
        // own. Both decide the SHAPE of the org rather than doing work inside
        // it, and a synonym ring is a second place for the answer to drift.
        let org_admin = PrincipalFacts {
            admin_orgs: vec![org()],
            ..facts()
        };
        for a in [
            Action::ManageLocations,
            Action::ManageOrgRoles,
            Action::ManageAssignments,
        ] {
            assert!(allows(&org_admin, a, &Resource::org(org())));
        }

        // A plain member may not. This is the load-bearing half: a store
        // manager holding a tenant-defined role is not thereby able to invent
        // new ones, or to create the locations work is routed to.
        let member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        for a in [
            Action::ManageLocations,
            Action::ManageOrgRoles,
            Action::ManageAssignments,
        ] {
            assert!(!allows(&member, a, &Resource::org(org())));
        }
    }

    #[test]
    fn publishing_to_the_org_is_an_admin_act_and_a_worker_may_not_do_it() {
        // `ManageDocuments` joins the two shape-changing actions above on
        // `Ring::OrgAdmin`. What is worth pinning is the LOWER edge, because
        // this action's whole subject is the frontline: the Knowledge base
        // exists to be read on a tablet in a kitchen, and the person holding
        // that tablet must not be able to edit the SOP they are following.
        let org_admin = PrincipalFacts {
            admin_orgs: vec![org()],
            ..facts()
        };
        assert!(allows(
            &org_admin,
            Action::ManageDocuments,
            &Resource::org(org())
        ));

        // A plain org member — an assistant manager with a login — may read
        // everything published and write none of it in v1.
        let member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        assert!(!allows(
            &member,
            Action::ManageDocuments,
            &Resource::org(org())
        ));

        // The narrowest standing there is. A frontline worker is enrolled by
        // PIN on a shared device and holds no `org_members` row, so the only
        // way this could ever pass is if some ring started reading
        // `frontline_orgs` as if it were membership. That is the failure this
        // assertion exists to catch.
        let worker = PrincipalFacts {
            frontline_orgs: vec![org()],
            ..facts()
        };
        assert!(!allows(
            &worker,
            Action::ManageDocuments,
            &Resource::org(org())
        ));

        // Admin of a DIFFERENT org. Documents are the first org-wide library
        // in the model, so "admin somewhere" reaching one is the cross-tenant
        // shape both #3050 and #3048 shipped once.
        let elsewhere = PrincipalFacts {
            admin_orgs: vec![other_org()],
            member_orgs: vec![other_org()],
            ..facts()
        };
        assert!(!allows(
            &elsewhere,
            Action::ManageDocuments,
            &Resource::org(org())
        ));
    }

    /// `ALL` is internally consistent — and what that does NOT prove.
    ///
    /// `ALL` is a hand-written array, so adding an `Action` and forgetting to
    /// list it compiles cleanly and drops that action from every sweep that
    /// iterates it, including `an_empty_principal_is_denied_every_action`
    /// below — the only fail-closed check over the whole surface. A new ring
    /// would then be untested by the test written to catch exactly that.
    ///
    /// Not hypothetical: merging main into the document branch got this array's
    /// length wrong, and the only thing that objected was its type annotation.
    ///
    /// **Completeness is not enforced here and cannot be.** Rust has no way to
    /// enumerate an enum's variants without a derive, and this crate is
    /// deliberately limited to `uuid` + `tracing` — the constraint that lets the
    /// model be tested without a database (`crates/kernel/authz/CLAUDE.md`). Adding
    /// `strum` to buy one assertion would spend that.
    ///
    /// So this checks the two halves that ARE checkable, and the practical
    /// backstop for the third is `as_str`: its match has no wildcard, so a new
    /// variant fails to compile until somebody names it, and the person naming
    /// it is looking at this array three screens up.
    #[test]
    fn all_is_internally_consistent() {
        let mut names: Vec<&str> = Action::ALL.iter().map(|a| a.as_str()).collect();
        let declared = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(
            declared,
            names.len(),
            "`ALL` lists the same action twice — a sweep would test it twice and another not at all"
        );
        // NOT a second length check — `declared` is `ALL.len()` by
        // construction, so comparing the two could never fail, and the first
        // version of this test shipped that tautology under a message implying
        // it checked the `[Action; 42]` annotation. That is the compiler's job
        // and the docstring above says so.
        //
        // Every ring must be reachable instead: an action whose ring nothing in
        // `ALL` maps to is a ring no differential case can ever exercise, which
        // is the failure this file exists to prevent.
        // Every ring an action can name must be named by SOME action in `ALL`.
        // Iterating the actions and collecting their rings would be circular;
        // this walks the mapping the other way, from a list of rings that the
        // `ring()` match must stay exhaustive over.
        for ring in [
            Ring::Read,
            Ring::MemberStrict,
            Ring::OrgAdmin,
            Ring::OrgAdminStrict,
            Ring::OwnerOnly,
            Ring::WorkspaceAdmin,
            Ring::WorkspaceEdit,
            Ring::AppAccess,
            Ring::WorkspaceData,
            Ring::StaffReach(Cap::DevelopApps),
            Ring::StaffReach(Cap::OperatePlatform),
            Ring::Factory,
            Ring::CompileCheck,
            Ring::PromoteOverride,
        ] {
            assert!(
                Action::ALL.iter().any(|a| a.ring() == ring),
                "no action in `ALL` sits on {ring:?} — that ring is unreachable from every \
                 sweep that iterates `ALL`, including the fail-closed one below"
            );
        }
    }

    #[test]
    fn an_empty_principal_is_denied_every_action() {
        // Fail-closed, restated across the two new actions as well as the
        // existing ones — a new `Action` that forgot its ring would show up
        // here as a principal with no facts being allowed something.
        //
        // What this does NOT test, and cannot: that no ring reads a
        // tenant-defined role. That is a compile-time property — there is
        // deliberately no `PrincipalFacts` field carrying one, so holding
        // "Store Manager" is unreadable by `allows` rather than merely
        // ignored. If a future change adds such a field, the argument for it
        // belongs in that change; pretending to assert it here would be a test
        // that passes for the wrong reason.
        let nobody = facts();
        for a in Action::ALL {
            assert!(
                !allows(&nobody, a, &Resource::org(org())),
                "{a:?} was allowed for a principal with no facts"
            );
        }
    }

    #[test]
    fn a_frontline_worker_reaches_exactly_the_apps_they_were_granted() {
        // The narrowest standing in the model. A frontline worker is enrolled by
        // PIN on a shared tablet and holds NO org membership by design — giving
        // them one would hand them Airhouse settings and, via
        // EffectiveWorkspaceRole, Databases and Secrets.
        let granted = Uuid::from_u128(1101);
        let other = Uuid::from_u128(1102);

        let worker = PrincipalFacts {
            frontline_orgs: vec![org()],
            app_memberships: vec![granted],
            ..facts() // note: NO member_orgs, NO admin_orgs
        };

        // The granted app, restricted or not.
        assert!(allows(
            &worker,
            Action::AppAccess,
            &Resource::app_with_visibility(granted, org(), true)
        ));
        assert!(allows(
            &worker,
            Action::AppAccess,
            &Resource::app_with_visibility(granted, org(), false)
        ));

        // An app in the same org they were NOT granted — including an org-wide
        // one. This is the case worth pinning: an org-visible app is visible to
        // org MEMBERS, and a worker is not one. If this ever flips, every worker
        // on a store's roster gets every app in the tenant the day somebody
        // makes one app org-wide.
        assert!(!allows(
            &worker,
            Action::AppAccess,
            &Resource::app_with_visibility(other, org(), false)
        ));
    }

    #[test]
    fn frontline_standing_does_not_leak_past_its_org_or_into_other_rings() {
        let app_id = Uuid::from_u128(1103);
        let elsewhere = Uuid::from_u128(1104);

        // Standing in a DIFFERENT org does not reach this org's app, even with
        // the grant row — the two terms are ANDed for exactly this reason.
        let wrong_org = PrincipalFacts {
            frontline_orgs: vec![elsewhere],
            app_memberships: vec![app_id],
            ..facts()
        };
        assert!(!allows(
            &wrong_org,
            Action::AppAccess,
            &Resource::app_with_visibility(app_id, org(), true)
        ));

        // And in the right org, the standing buys NOTHING outside the two app
        // rings (`AppAccess`, and `WorkspaceData` below). If a later change reads
        // `frontline_orgs` in a third, this is what catches it.
        let worker = PrincipalFacts {
            frontline_orgs: vec![org()],
            app_memberships: vec![app_id],
            ..facts()
        };
        assert!(!allows(&worker, Action::OrgRead, &Resource::org(org())));
        assert!(!allows(
            &worker,
            Action::AppAdmin,
            &Resource::app(app_id, org())
        ));
    }

    #[test]
    fn workspace_data_plane_admits_members_and_granted_workers_only() {
        let ws = Uuid::from_u128(1201);
        let next_door = Uuid::from_u128(1202);
        let app_here = Uuid::from_u128(1203);
        let here = Resource::workspace(ws, org());

        // A member reaches their org's data plane, and nobody reaches a foreign one.
        let member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        assert!(allows(&member, Action::WorkspaceDataAccess, &here));
        assert!(!allows(
            &member,
            Action::WorkspaceDataAccess,
            &Resource::workspace(ws, Uuid::from_u128(7))
        ));

        // A worker granted an app published from THIS workspace: in. The same
        // worker at the workspace next door: out. The grant is per workspace,
        // never per org — this is the case the gate used to hand-decide because
        // the ring, asked about a workspace, could not see an app grant at all.
        let worker = PrincipalFacts {
            frontline_orgs: vec![org()],
            app_memberships: vec![app_here],
            frontline_workspace_grants: vec![ws],
            ..facts() // NO member_orgs
        };
        assert!(allows(&worker, Action::WorkspaceDataAccess, &here));
        assert!(!allows(
            &worker,
            Action::WorkspaceDataAccess,
            &Resource::workspace(next_door, org())
        ));

        // Standing without a grant, and a grant without standing — the rows a
        // suspended worker leaves behind. Both out; the two facts are ANDed.
        let standing_only = PrincipalFacts {
            frontline_orgs: vec![org()],
            ..facts()
        };
        assert!(!allows(&standing_only, Action::WorkspaceDataAccess, &here));
        let rows_only = PrincipalFacts {
            app_memberships: vec![app_here],
            frontline_workspace_grants: vec![ws],
            ..facts()
        };
        assert!(!allows(&rows_only, Action::WorkspaceDataAccess, &here));

        // The workspace fact buys a worker nothing outside this ring: not the
        // workspace itself, not the org.
        assert!(!allows(&worker, Action::WorkspaceEdit, &here));
        assert!(!allows(&worker, Action::WorkspaceManage, &here));
        assert!(!allows(&worker, Action::OrgRead, &Resource::org(org())));
    }

    #[test]
    fn app_grant_ring_is_officer_staff_or_manage_apps_partner() {
        let app = Resource::app(Uuid::from_u128(990), org());

        // Org officers decide their org's audiences.
        let owner = PrincipalFacts {
            owned_orgs: vec![org()],
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        let org_admin = PrincipalFacts {
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        assert!(allows(&owner, Action::AppAccessManage, &app));
        assert!(allows(&org_admin, Action::AppAccessManage, &app));

        // Both Oxy operator tiers reach it.
        for staff in [
            PrincipalFacts {
                platform: global_admin_standing(),
                ..facts()
            },
            PrincipalFacts {
                is_global_owner: true,
                ..facts()
            },
        ] {
            assert!(allows(&staff, Action::AppAccessManage, &app));
        }

        // A `manage_apps` partner CAN — naming an audience is app lifecycle. This is
        // the exact inverse of AppAdmin, which has no partner term at all.
        let manage_partner = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &[Cap::ManageApps])],
            ..facts()
        };
        assert!(allows(&manage_partner, Action::AppAccessManage, &app));
        assert!(!allows(&manage_partner, Action::AppAdmin, &app));

        // ...but a `develop_apps`-only partner CANNOT. The split holds in this
        // direction too: building an app is not staffing it.
        let dev_only = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &[Cap::DevelopApps])],
            ..facts()
        };
        assert!(!allows(&dev_only, Action::AppAccessManage, &app));

        // A capability held over a DIFFERENT org authorizes nothing here.
        let elsewhere = PrincipalFacts {
            partners: vec![standing(
                partner_org(),
                Uuid::from_u128(991),
                &[Cap::ManageApps],
            )],
            ..facts()
        };
        assert!(!allows(&elsewhere, Action::AppAccessManage, &app));

        // A plain org member cannot restaff an app, and neither can an app admin —
        // running an app's privileged surface is not deciding who reaches it.
        let plain_member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        assert!(!allows(&plain_member, Action::AppAccessManage, &app));
        let app_admin = PrincipalFacts {
            member_orgs: vec![org()],
            app_memberships: vec![app.id],
            app_admin_memberships: vec![app.id],
            ..facts()
        };
        assert!(allows(&app_admin, Action::AppAdmin, &app));
        assert!(!allows(&app_admin, Action::AppAccessManage, &app));

        // An outsider holds nothing.
        assert!(!allows(&facts(), Action::AppAccessManage, &app));
    }

    #[test]
    fn app_membership_facts_do_not_leak_into_other_rings() {
        // Pins the blast radius: holding an app-admin row must not confer org or
        // workspace authority — the failure mode if a future ring reads these sets.
        let app_id = Uuid::from_u128(970);
        let f = PrincipalFacts {
            member_orgs: vec![org()],
            app_memberships: vec![app_id],
            app_admin_memberships: vec![app_id],
            ..facts()
        };
        assert!(!allows(&f, Action::MemberSetRole, &Resource::org(org())));
        assert!(!allows(&f, Action::OrgBilling, &Resource::org(org())));
        assert!(!allows(&f, Action::OrgOwnerManage, &Resource::org(org())));
        assert!(!allows(
            &f,
            Action::WorkspaceManage,
            &Resource::workspace(Uuid::from_u128(971), org())
        ));
        assert!(!allows(&f, Action::PlatformOps, &Resource::platform()));
    }

    #[test]
    fn partner_ceiling_is_per_capability_and_scoped_to_the_acting_partner() {
        let a = partner_org();
        let b = Uuid::from_u128(901);
        // Acting as partner A, on A's client.
        let as_a = Resource::partner_client(org(), a);

        // A grants manage_apps (lifecycle) but NOT develop_apps (the data plane). This
        // split is the one a coarse model collapses — and collapsing it hands a
        // lifecycle-only partner another tenant's app data.
        let lifecycle_only = PrincipalFacts {
            partners: vec![standing(a, org(), &[Cap::ManageApps])],
            ..facts()
        };
        assert!(allows(&lifecycle_only, Action::PartnerManageApps, &as_a));
        assert!(!allows(&lifecycle_only, Action::PartnerDevelopApps, &as_a));
        assert!(!allows(
            &lifecycle_only,
            Action::AppAccess,
            &Resource::org(org())
        ));
        // Holding one capability grants no other.
        assert!(!allows(
            &lifecycle_only,
            Action::PartnerManageBilling,
            &as_a
        ));
        assert!(!allows(&lifecycle_only, Action::PartnerViewAudit, &as_a));

        // THE SCOPE PROPERTY. Operating BOTH A and B, where only B grants view_audit:
        // acting as A must not borrow B's ceiling, even over a client both manage.
        let two = PrincipalFacts {
            partners: vec![
                standing(a, org(), &[Cap::ManageApps]),
                standing(b, org(), &[Cap::ViewAudit]),
            ],
            ..facts()
        };
        assert!(allows(
            &two,
            Action::PartnerViewAudit,
            &Resource::partner_client(org(), b)
        ));
        assert!(
            !allows(&two, Action::PartnerViewAudit, &as_a),
            "acting as A must not borrow B's ceiling — the scope a flattened model drops"
        );

        // A capability over one client says nothing about another.
        let elsewhere = PrincipalFacts {
            partners: vec![standing(a, org(), &[Cap::ViewAudit])],
            ..facts()
        };
        assert!(!allows(
            &elsewhere,
            Action::PartnerViewAudit,
            &Resource::partner_client(other_org(), a)
        ));

        // A partner decision must NAME the partner being acted as; an unscoped resource
        // can never authorize one.
        assert!(!allows(
            &two,
            Action::PartnerViewAudit,
            &Resource::org(org())
        ));

        // An empty ceiling holds nothing; a plain member holds no partner capability.
        let no_ceiling = PrincipalFacts {
            partners: vec![standing(a, org(), &[])],
            ..facts()
        };
        for cap in Cap::ALL {
            // The platform-only capabilities have no partner action, and that is the
            // asymmetry the two tiers are built on: a distributor can never operate
            // Oxy, edit the partner registry, or read across every tenant. `None` here
            // is an assertion, not a gap — if one of these ever gains a partner action
            // the ceiling has been widened and this arm must be reconsidered.
            let action = match cap {
                Cap::ManageMembers => Action::PartnerManageMembers,
                Cap::ManageApps => Action::PartnerManageApps,
                Cap::DevelopApps => Action::PartnerDevelopApps,
                Cap::ViewAudit => Action::PartnerViewAudit,
                Cap::ManageBilling => Action::PartnerManageBilling,
                Cap::ManageSecrets => Action::PartnerManageSecrets,
                Cap::CreateOrgs => Action::PartnerCreateOrgs,
                Cap::ManageOrgSettings => Action::PartnerManageOrgSettings,
                Cap::ViewTenants
                | Cap::ManagePartners
                | Cap::OperatePlatform
                | Cap::ManagePlatformGrants
                | Cap::CheckApps => continue,
            };
            assert!(
                !allows(&no_ceiling, action, &as_a),
                "{cap:?} leaked with no ceiling"
            );
        }
        let member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        assert!(!allows(&member, Action::PartnerManageApps, &as_a));
    }

    #[test]
    fn an_assumed_standing_is_the_ceiling_and_no_more() {
        // Staff looking through a partner's eyes get a standing exactly like a real
        // operator's — the partner's ceiling, never more. This is what the model used
        // to be blind to: the console's scope knew about the override and the facts
        // didn't, so the rings would have denied staff their own console.
        let a = partner_org();
        let assumed = PrincipalFacts {
            partners: vec![standing(a, org(), &[Cap::ManageApps, Cap::ViewAudit])],
            // Staff, but that must not add anything on the partner rings.
            is_global_owner: true,
            ..facts()
        };
        let as_a = Resource::partner_client(org(), a);
        assert!(allows(&assumed, Action::PartnerManageApps, &as_a));
        assert!(allows(&assumed, Action::PartnerViewAudit, &as_a));
        // Off in the ceiling stays off — on a PARTNER ring, staff see the same walls the
        // customer does. Assuming a partner does not widen what that partner may do.
        assert!(!allows(&assumed, Action::PartnerManageBilling, &as_a));
        assert!(!allows(&assumed, Action::PartnerDevelopApps, &as_a));
        // AppAccess is deliberately NOT asserted here: it is not a partner ring. It
        // grants any Oxy operator directly, so this principal reaches it on their staff
        // standing regardless of the ceiling — a different question with a different
        // answer, and conflating the two is how a ring gets modeled wrong.
    }

    #[test]
    fn workspace_rename_admits_org_admin_or_the_creator_only() {
        let ws = Uuid::from_u128(800);
        // A plain member who CREATED this workspace.
        let creator = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        let by_creator = Resource::workspace_with_creator(ws, org(), Some(user()));
        assert!(allows(&creator, Action::WorkspaceRename, &by_creator));

        // The same plain member on a workspace someone ELSE created: denied.
        let by_other = Resource::workspace_with_creator(ws, org(), Some(Uuid::from_u128(101)));
        assert!(!allows(&creator, Action::WorkspaceRename, &by_other));
        // ...and when the creator is unknown.
        let by_nobody = Resource::workspace_with_creator(ws, org(), None);
        assert!(!allows(&creator, Action::WorkspaceRename, &by_nobody));

        // An org admin renames any workspace, creator or not.
        let admin = PrincipalFacts {
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        assert!(allows(&admin, Action::WorkspaceRename, &by_other));

        // The creator claim is confined to rename — it must not imply a privileged
        // workspace action.
        assert!(!allows(&creator, Action::WorkspaceManage, &by_creator));
        // ...nor reach an outsider's workspace.
        let outsider = PrincipalFacts {
            member_orgs: vec![other_org()],
            ..facts()
        };
        assert!(!allows(&outsider, Action::WorkspaceRename, &by_other));
    }

    #[test]
    fn platform_tier_reads_only_global_flags_and_is_unreachable_from_a_tenant_role() {
        let p = Resource::platform();
        let ga = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        let go = PrincipalFacts {
            is_global_owner: true,
            ..facts()
        };
        // platform_ops: either global.
        assert!(allows(&ga, Action::PlatformOps, &p));
        assert!(allows(&go, Action::PlatformOps, &p));
        // There is no admin-only action: both tiers reach every operator surface.
        // platform_owner_only: OWNER only.
        assert!(allows(&go, Action::PlatformOwnerOnly, &p));
        assert!(!allows(&ga, Action::PlatformOwnerOnly, &p));

        // The isolation property: no tenant standing — however senior — reaches the
        // platform. Platform is parentless, so no org set can resolve onto it.
        let org_owner = PrincipalFacts {
            owned_orgs: vec![org()],
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            partners: vec![standing(partner_org(), org(), &Cap::ALL)],
            ..facts()
        };
        assert!(!allows(&org_owner, Action::PlatformOps, &p));
        assert!(!allows(&org_owner, Action::PlatformOwnerOnly, &p));
        // And the converse: a platform action can't be smuggled onto a tenant org.
        assert!(!allows(
            &go,
            Action::PlatformOwnerOnly,
            &Resource::org(org())
        ));
    }

    // ── The capability split ──────────────────────────────────────────────────
    // What the platform tier buys once staff standing is `(scope × caps)` instead of a
    // boolean. Each test below fails against the old model.

    /// Provisioning an OLTP database creates a **billable** project at the
    /// provider, so it sits behind `OperatePlatform` rather than the staff
    /// door. An App Operator ships apps and nothing else.
    #[test]
    fn oltp_provisioning_is_operator_work_not_app_work() {
        let ga = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        assert!(allows(&ga, Action::PlatformOltp, &Resource::platform()));

        let op = PrincipalFacts {
            platform: app_operator_standing(Scope::All),
            ..facts()
        };
        assert!(
            !allows(&op, Action::PlatformOltp, &Resource::platform()),
            "an app operator must not provision a billable database"
        );

        // And no tenant standing reaches the operator surface, however senior.
        let owner = PrincipalFacts {
            owned_orgs: [org()].into(),
            ..facts()
        };
        assert!(
            !allows(&owner, Action::PlatformOltp, &Resource::platform()),
            "an org owner has no platform reach"
        );
    }

    /// Airhouse rides the same ring, and must answer identically for every
    /// standing — a divergence would mean a grant that provisions one data
    /// plane but not the other, which nothing in the product describes.
    #[test]
    fn airhouse_provisioning_answers_exactly_as_oltp_does() {
        for facts in [
            PrincipalFacts {
                platform: global_admin_standing(),
                ..facts()
            },
            PrincipalFacts {
                platform: app_operator_standing(Scope::All),
                ..facts()
            },
            PrincipalFacts {
                owned_orgs: [org()].into(),
                ..facts()
            },
            facts(),
        ] {
            assert_eq!(
                allows(&facts, Action::PlatformAirhouse, &Resource::platform()),
                allows(&facts, Action::PlatformOltp, &Resource::platform()),
                "airhouse and oltp must not diverge"
            );
        }
    }

    /// A partner provisions for the client orgs it manages, and only those.
    #[test]
    fn a_partner_provisions_oltp_only_for_its_own_clients() {
        let f = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &[Cap::ManageOrgSettings])],
            ..facts()
        };
        assert!(allows(
            &f,
            Action::PartnerManageOltp,
            &Resource::partner_client(org(), partner_org())
        ));

        let someone_elses = Uuid::from_u128(4242);
        assert!(
            !allows(
                &f,
                Action::PartnerManageOltp,
                &Resource::partner_client(someone_elses, partner_org())
            ),
            "a partner must not provision for an org it does not manage"
        );

        // The capability is the gate, not partnership itself.
        let no_cap = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &[Cap::DevelopApps])],
            ..facts()
        };
        assert!(!allows(
            &no_cap,
            Action::PartnerManageOltp,
            &Resource::partner_client(org(), partner_org())
        ));
    }

    /// **The bug this design exists to fix.** `Ring::OwnerOnly` gates
    /// `Action::OrgOwnerManage` — "delete, ownership transfer, owner-promotion" — and
    /// its staff term used to be the bare global flag. Every Global Admin could
    /// therefore delete any tenant, including the ones who only ship custom apps.
    #[test]
    fn an_app_operator_cannot_delete_an_org() {
        let op = PrincipalFacts {
            platform: app_operator_standing(Scope::All),
            ..facts()
        };
        assert!(
            !allows(&op, Action::OrgOwnerManage, &Resource::org(org())),
            "an app operator must never reach org deletion / ownership transfer"
        );

        // The Global Admin preset still does, so this subtracts from exactly one role.
        let ga = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        assert!(allows(&ga, Action::OrgOwnerManage, &Resource::org(org())));
    }

    /// Everything else an app-only role must not inherit from staff standing.
    #[test]
    fn an_app_operator_holds_no_tenant_authority_beyond_apps() {
        let op = PrincipalFacts {
            platform: app_operator_standing(Scope::All),
            ..facts()
        };
        let o = Resource::org(org());
        let ws = Resource::workspace(Uuid::from_u128(77), org());

        for (action, resource) in [
            (Action::MemberInvite, &o),
            (Action::MemberSetRole, &o),
            (Action::MemberRemove, &o),
            (Action::OrgOwnerManage, &o),
            (Action::OrgBilling, &o),
            (Action::OrgRead, &o),
            (Action::WorkspaceManage, &ws),
            (Action::WorkspaceEdit, &ws),
            (Action::WorkspaceRename, &ws),
            (Action::WorkspaceOxyAccess, &ws),
            (Action::WorkspacePreview, &ws),
        ] {
            assert!(
                !allows(&op, action, resource),
                "{action:?} leaked to an app operator"
            );
        }
    }

    /// Previews are staff tooling: an all-scope Global Admin and the Global Owner
    /// reach them, tenant standing of any rank does not, and a partner does not.
    #[test]
    fn workspace_preview_is_staff_only() {
        let ws = Resource::workspace(Uuid::from_u128(77), org());
        let ga = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        let owner = PrincipalFacts {
            is_global_owner: true,
            ..facts()
        };
        // A member of the org as well as staff: membership neither grants nor
        // blocks a staff tool, so the grant still answers.
        let ga_member = PrincipalFacts {
            member_orgs: vec![org()],
            platform: global_admin_standing(),
            ..facts()
        };
        assert!(allows(&ga, Action::WorkspacePreview, &ws));
        assert!(allows(&owner, Action::WorkspacePreview, &ws));
        assert!(allows(&ga_member, Action::WorkspacePreview, &ws));

        let org_owner = PrincipalFacts {
            owned_orgs: vec![org()],
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        let partner = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &Cap::ALL)],
            ..facts()
        };
        let elevated = PrincipalFacts {
            member_orgs: vec![org()],
            ws_admin_override: vec![Uuid::from_u128(77)],
            ..facts()
        };
        for (who, f) in [
            ("org owner", &org_owner),
            ("partner with every cap", &partner),
            ("workspace admin override", &elevated),
            ("nobody", &facts()),
        ] {
            assert!(
                !allows(f, Action::WorkspacePreview, &ws),
                "{who} must not reach a staff-only preview"
            );
        }
    }

    /// The Factory has three doors and no fourth. Staff reach it as they reach a
    /// preview; the org's owners and admins reach it by that role; any other member
    /// reaches it only through a grant for THIS workspace. A workspace role does not
    /// count, however high.
    #[test]
    fn factory_use_is_staff_an_org_officer_or_a_granted_member_and_nothing_else() {
        let ws_id = Uuid::from_u128(77);
        let ws = Resource::workspace(ws_id, org());
        let granted = PrincipalFacts {
            member_orgs: vec![org()],
            factory_workspaces: vec![ws_id],
            ..facts()
        };
        let ga = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        let owner = PrincipalFacts {
            is_global_owner: true,
            ..facts()
        };
        let ga_member = PrincipalFacts {
            member_orgs: vec![org()],
            platform: global_admin_standing(),
            ..facts()
        };
        let org_admin = PrincipalFacts {
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        let org_owner = PrincipalFacts {
            owned_orgs: vec![org()],
            admin_orgs: vec![org()],
            member_orgs: vec![org()],
            ..facts()
        };
        for (who, f) in [
            ("granted member", &granted),
            ("global admin", &ga),
            ("global owner", &owner),
            ("global admin who is also a plain member", &ga_member),
            ("org admin without a grant", &org_admin),
            ("org owner without a grant", &org_owner),
        ] {
            assert!(
                allows(f, Action::FactoryUse, &ws),
                "{who} must reach the Factory"
            );
        }

        let plain_member = PrincipalFacts {
            member_orgs: vec![org()],
            ..facts()
        };
        let admin_of_elsewhere = PrincipalFacts {
            admin_orgs: vec![other_org()],
            member_orgs: vec![other_org()],
            ..facts()
        };
        let workspace_admin = PrincipalFacts {
            member_orgs: vec![org()],
            ws_admin_override: vec![ws_id],
            ..facts()
        };
        let partner = PrincipalFacts {
            partners: vec![standing(partner_org(), org(), &Cap::ALL)],
            ..facts()
        };
        let app_operator = PrincipalFacts {
            platform: app_operator_standing(Scope::All),
            ..facts()
        };
        for (who, f) in [
            ("plain member", &plain_member),
            ("an admin of another org", &admin_of_elsewhere),
            ("workspace admin override", &workspace_admin),
            ("partner with every cap", &partner),
            ("app operator", &app_operator),
            ("nobody", &facts()),
        ] {
            assert!(
                !allows(f, Action::FactoryUse, &ws),
                "{who} must not reach the Factory without a grant"
            );
        }

        // The officer term reads a tenant resource only, never the platform singleton.
        assert!(!allows(
            &org_owner,
            Action::FactoryUse,
            &Resource::platform()
        ));
    }

    /// A grant is for one workspace, and a filter on the org rather than a way into
    /// it: another workspace's grant, a removed member's leftover row and a decision
    /// on the org or the platform singleton all read as no grant.
    #[test]
    fn a_factory_grant_is_per_workspace_and_needs_membership() {
        let ws_id = Uuid::from_u128(77);
        let ws = Resource::workspace(ws_id, org());
        let other_ws = Resource::workspace(Uuid::from_u128(78), org());

        let granted = PrincipalFacts {
            member_orgs: vec![org()],
            factory_workspaces: vec![ws_id],
            ..facts()
        };
        assert!(allows(&granted, Action::FactoryUse, &ws));
        assert!(!allows(&granted, Action::FactoryUse, &other_ws));
        assert!(!allows(&granted, Action::FactoryUse, &Resource::org(org())));
        assert!(!allows(&granted, Action::FactoryUse, &Resource::platform()));

        let removed_member = PrincipalFacts {
            factory_workspaces: vec![ws_id],
            ..facts()
        };
        assert!(
            !allows(&removed_member, Action::FactoryUse, &ws),
            "a grant row without membership of the org opens nothing"
        );

        let member_of_elsewhere = PrincipalFacts {
            member_orgs: vec![other_org()],
            factory_workspaces: vec![ws_id],
            ..facts()
        };
        assert!(!allows(&member_of_elsewhere, Action::FactoryUse, &ws));
    }

    /// Staff reach honours the grant's scope, exactly like a preview: bounded to
    /// one org, the Factory of that org's workspaces and no other's.
    #[test]
    fn factory_use_for_staff_honours_grant_scope() {
        let here = Resource::workspace(Uuid::from_u128(77), org());
        let there = Resource::workspace(Uuid::from_u128(78), other_org());
        let bounded = admin_over(Scope::Orgs(vec![org()]));
        assert!(allows(&bounded, Action::FactoryUse, &here));
        assert!(!allows(&bounded, Action::FactoryUse, &there));
    }

    /// Scope is consulted, because the resource is a tenant's workspace: a grant
    /// bounded to one org previews that org and no other. And the ring refuses
    /// the platform singleton, whose nil org an all-scope grant would satisfy.
    #[test]
    fn workspace_preview_honours_grant_scope_and_refuses_the_platform() {
        let here = Resource::workspace(Uuid::from_u128(77), org());
        let there = Resource::workspace(Uuid::from_u128(78), other_org());
        let bounded = admin_over(Scope::Orgs(vec![org()]));
        assert!(allows(&bounded, Action::WorkspacePreview, &here));
        assert!(!allows(&bounded, Action::WorkspacePreview, &there));

        let ga = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        assert!(!allows(
            &ga,
            Action::WorkspacePreview,
            &Resource::platform()
        ));
    }

    /// The other half: the role must actually work. Both app capabilities reach their
    /// rings, on a restricted app as well as an open one.
    #[test]
    fn an_app_operator_reaches_every_app_ring() {
        let op = PrincipalFacts {
            platform: app_operator_standing(Scope::All),
            ..facts()
        };
        let app_id = Uuid::from_u128(55);
        let open = Resource::app(app_id, org());
        let restricted = Resource::app_with_visibility(app_id, org(), true);

        assert!(allows(&op, Action::AppAccess, &open));
        assert!(allows(&op, Action::AppAccess, &restricted));
        assert!(allows(&op, Action::AppAdmin, &open));
        assert!(allows(&op, Action::AppAccessManage, &open));
    }

    /// Console sections are gated by capability, so one `/admin` shell serves several
    /// staff roles. The DOOR (`PlatformOps`) opens for any standing — that is what
    /// makes it a door and not an authority.
    #[test]
    fn console_sections_are_gated_by_capability_not_by_being_staff() {
        let p = Resource::platform();
        let op = PrincipalFacts {
            platform: app_operator_standing(Scope::All),
            ..facts()
        };

        assert!(allows(&op, Action::PlatformOps, &p), "the door must open");
        assert!(allows(&op, Action::PlatformApps, &p));

        for action in [
            Action::PlatformOrgs,
            Action::PlatformOrgCreate,
            Action::PlatformUsers,
            Action::PlatformPartners,
            Action::PlatformOperate,
            Action::PlatformAudit,
            Action::PlatformExplorer,
            Action::PlatformOwnerOnly,
        ] {
            assert!(
                !allows(&op, action, &p),
                "{action:?} leaked to an app operator"
            );
        }

        // A Global Admin still reaches every section except the owner-only ones.
        let ga = PrincipalFacts {
            platform: global_admin_standing(),
            ..facts()
        };
        for action in [
            Action::PlatformApps,
            Action::PlatformOrgs,
            Action::PlatformOrgCreate,
            Action::PlatformUsers,
            Action::PlatformPartners,
            Action::PlatformOperate,
            Action::PlatformAudit,
            Action::PlatformExplorer,
        ] {
            assert!(
                allows(&ga, action, &p),
                "{action:?} regressed for a global admin"
            );
        }
        assert!(!allows(&ga, Action::PlatformOwnerOnly, &p));
    }

    /// **Caps gate verbs; scope filters rows.** A scoped operator passes the console
    /// door — there is no org on `Resource::platform()` to check scope against — and is
    /// narrowed inside its tenant reach. Handlers own the row filter
    /// (`PrincipalFacts::platform_scope`); asserting the door closes here would be
    /// asserting the wrong design.
    #[test]
    fn scope_narrows_tenant_reach_and_deliberately_not_the_console_door() {
        let mine = org();
        let theirs = Uuid::from_u128(4242);
        let op = PrincipalFacts {
            platform: app_operator_standing(Scope::Orgs(vec![mine])),
            ..facts()
        };

        assert!(allows(
            &op,
            Action::AppAdmin,
            &Resource::app(Uuid::from_u128(1), mine)
        ));
        assert!(
            !allows(
                &op,
                Action::AppAdmin,
                &Resource::app(Uuid::from_u128(2), theirs)
            ),
            "scope must fence tenant reach"
        );

        // The door, by design, does not consult scope.
        assert!(allows(&op, Action::PlatformApps, &Resource::platform()));
        assert_eq!(op.platform_scope(), Some(&Scope::Orgs(vec![mine])));
    }

    /// An empty scope reaches nothing — fail closed, not "unbounded by omission".
    #[test]
    fn an_empty_scope_grants_nothing() {
        let op = PrincipalFacts {
            platform: app_operator_standing(Scope::Orgs(vec![])),
            ..facts()
        };
        assert!(!allows(
            &op,
            Action::AppAdmin,
            &Resource::app(Uuid::from_u128(1), org())
        ));
    }

    /// The Global Owner is still a boolean and still reaches everything, scope-free.
    #[test]
    fn the_global_owner_is_unaffected_by_the_capability_split() {
        let go = PrincipalFacts {
            is_global_owner: true,
            ..facts()
        };
        assert!(allows(&go, Action::OrgOwnerManage, &Resource::org(org())));
        assert!(allows(
            &go,
            Action::PlatformOwnerOnly,
            &Resource::platform()
        ));
        assert!(allows(&go, Action::PlatformApps, &Resource::platform()));
        assert!(go.platform_scope().is_some_and(Scope::is_all));
    }

    /// Staff standing must not out-rank a REAL membership — the pre-existing rule,
    /// re-pinned now that the term is per-capability rather than one flag.
    #[test]
    fn a_capability_still_does_not_out_rank_a_real_membership() {
        let staffer_who_is_a_plain_member = PrincipalFacts {
            member_orgs: vec![org()],
            platform: global_admin_standing(),
            ..facts()
        };
        assert!(
            !allows(
                &staffer_who_is_a_plain_member,
                Action::MemberSetRole,
                &Resource::org(org())
            ),
            "a staffer who is a real plain member is a plain member there"
        );
    }

    /// Stored ids are a wire contract: every capability and role round-trips, and an
    /// id this build doesn't know is DROPPED rather than guessed — so rolling back
    /// past a capability's introduction narrows reach instead of widening it.
    #[test]
    fn capability_and_role_ids_round_trip_and_unknown_ids_are_dropped() {
        for cap in Cap::ALL {
            assert_eq!(Cap::from_str(cap.as_str()), Some(cap));
        }
        for role in PlatformRole::ALL {
            assert_eq!(PlatformRole::from_str(role.as_str()), Some(role));
        }
        assert_eq!(Cap::from_str("manage_everything"), None);
        assert_eq!(PlatformRole::from_str("superuser"), None);
    }

    /// The preset is the unit that is administered; these are the exact expansions.
    #[test]
    fn role_presets_expand_to_the_documented_capabilities() {
        assert_eq!(
            PlatformRole::AppOperator.caps(),
            vec![Cap::ManageApps, Cap::DevelopApps]
        );
        // Platform billing rides `Ring::GlobalOwnerOnly`, so granting the cap would
        // imply a reach no ring honours.
        assert!(
            !PlatformRole::GlobalAdmin
                .caps()
                .contains(&Cap::ManageBilling)
        );
        assert_eq!(PlatformRole::GlobalAdmin.caps().len(), Cap::ALL.len() - 1);
    }

    /// A Global Admin bounded to `scope`.
    pub(super) fn admin_over(scope: Scope) -> PrincipalFacts {
        PrincipalFacts {
            platform: Some(PlatformStanding::from_role(
                PlatformRole::GlobalAdmin,
                scope,
            )),
            ..facts()
        }
    }
}
