//! The org's API access routes. Each handler names its door first — an
//! [`OrgAdminFor`](oxy_access::role_guards::OrgAdminFor)
//! extractor, so anyone but an org owner or admin gets 403 before anything is
//! parsed or read — and every mutation then takes [`SessionOnly`], so a key or
//! token gets 403 `session_required`.
//!
//! Bodies are read as bytes so a malformed one answers the contract's
//! `{ "error" }`, and an id that is not a UUID names nothing: 404.

use axum::body::Bytes;
use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::{Extension, Json};
use oxy_authn::ExtendTo;
use oxy_authn::extractor::SessionOnly;
use oxy_authn::token::account_access::{
    CreateAccountBody, CreateAccountTokenBody, PatchAccountBody,
};
use oxy_authn::token::issuer_trust_policy_access::{CreateIssuerPolicyBody, PatchIssuerPolicyBody};
use oxy_authn::token::trust_policy_access::{CreatePolicyBody, PatchPolicyBody};
use oxy_platform::db::establish_connection;
use oxy_surface_core::audit::RequestActor;
use uuid::Uuid;

use super::dto::{
    IssuerTrustPolicyDto, IssuerTrustPolicyList, OidcIssuerDto, OidcIssuerList, OrgTokenList,
    ServiceAccountDto, ServiceAccountList, TrustPolicyDto, TrustPolicyList,
};
use super::inventory::InventoryQuery;
use super::oidc_issuers::{self, CreateIssuerBody};
use super::oxygen_access::{AppAccessDto, AppAccessList, ApproveBody, Reads};
use super::token_policy::{self, TokenPolicyDto};
use super::{
    ManageApiAccess, ManagesServiceAccounts, ManagesTokenPolicy, RevokesTokenGrants,
    ViewsTokenInventory, account_tokens, accounts, inventory, issuer_trust_policies, oxygen_access,
    revoke_grant, trust_policies,
};
use crate::token_activity::{ActivityQuery, ActivityResponse, page_size};
use crate::user_tokens::dto::TokenDto;
use crate::user_tokens::error::TokenError;
use crate::user_tokens::handlers::{TokenList, TokenWithSecret, parse, token_id};
use oxy_access::role_guards::OrgAdminFor;

type Session = SessionOnly<ManageApiAccess>;

impl From<account_tokens::Minted> for TokenWithSecret {
    fn from(minted: account_tokens::Minted) -> Self {
        Self {
            token: minted.token,
            secret: minted.secret,
        }
    }
}

/// List the organization's service accounts
pub async fn list_service_accounts(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
) -> Result<Json<ServiceAccountList>, TokenError> {
    let db = establish_connection().await?;
    let service_accounts = accounts::list(&db, ctx.org.id).await?;
    Ok(Json(ServiceAccountList { service_accounts }))
}

/// Create a service account
pub async fn create_service_account(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    body: Bytes,
) -> Result<(StatusCode, Json<ServiceAccountDto>), TokenError> {
    let body: CreateAccountBody = parse(&body)?;
    let db = establish_connection().await?;
    let account = accounts::create(&db, &actor, ctx.org.id, body).await?;
    Ok((StatusCode::CREATED, Json(account)))
}

/// Read one service account
pub async fn get_service_account(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    Path((_org_id, sa_id)): Path<(Uuid, String)>,
) -> Result<Json<ServiceAccountDto>, TokenError> {
    let sa_id = token_id(&sa_id)?;
    let db = establish_connection().await?;
    Ok(Json(accounts::get(&db, ctx.org.id, sa_id).await?))
}

/// Edit a service account's description or role, or disable it
pub async fn update_service_account(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Path((_org_id, sa_id)): Path<(Uuid, String)>,
    body: Bytes,
) -> Result<Json<ServiceAccountDto>, TokenError> {
    let sa_id = token_id(&sa_id)?;
    let body: PatchAccountBody = parse(&body)?;
    let db = establish_connection().await?;
    let account = accounts::patch(&db, &actor, ctx.org.id, sa_id, body).await?;
    Ok(Json(account))
}

/// Delete a service account; its tokens are revoked with it
pub async fn delete_service_account(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Path((_org_id, sa_id)): Path<(Uuid, String)>,
) -> Result<StatusCode, TokenError> {
    let sa_id = token_id(&sa_id)?;
    let db = establish_connection().await?;
    accounts::delete(&db, &actor, ctx.org.id, sa_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// List a service account's tokens
pub async fn list_account_tokens(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    Path((_org_id, sa_id)): Path<(Uuid, String)>,
) -> Result<Json<TokenList>, TokenError> {
    let sa_id = token_id(&sa_id)?;
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    let tokens = account_tokens::list(&db, &account).await?;
    Ok(Json(TokenList { tokens }))
}

/// Create a service-account token; the secret is returned once
pub async fn create_account_token(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Path((_org_id, sa_id)): Path<(Uuid, String)>,
    body: Bytes,
) -> Result<(StatusCode, Json<TokenWithSecret>), TokenError> {
    let sa_id = token_id(&sa_id)?;
    let body: CreateAccountTokenBody = parse(&body)?;
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    let minted = account_tokens::create(&db, &actor, &account, body).await?;
    Ok((StatusCode::CREATED, Json(minted.into())))
}

/// Push out a service-account token's expiry
pub async fn extend_account_token(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Path((_org_id, sa_id, id)): Path<(Uuid, String, String)>,
    body: Bytes,
) -> Result<Json<TokenDto>, TokenError> {
    let (sa_id, id) = (token_id(&sa_id)?, token_id(&id)?);
    let target =
        ExtendTo::from_json(&parse::<serde_json::Value>(&body)?).map_err(TokenError::Invalid)?;
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    let token = account_tokens::extend(&db, &actor, &account, id, target).await?;
    Ok(Json(token))
}

/// Give a service-account token a new secret; the old one stops working
pub async fn regenerate_account_token(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Path((_org_id, sa_id, id)): Path<(Uuid, String, String)>,
) -> Result<Json<TokenWithSecret>, TokenError> {
    let (sa_id, id) = (token_id(&sa_id)?, token_id(&id)?);
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    let minted = account_tokens::regenerate(&db, &actor, &account, id).await?;
    Ok(Json(minted.into()))
}

/// Revoke a service-account token
pub async fn revoke_account_token(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Path((_org_id, sa_id, id)): Path<(Uuid, String, String)>,
) -> Result<StatusCode, TokenError> {
    let (sa_id, id) = (token_id(&sa_id)?, token_id(&id)?);
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    account_tokens::revoke(&db, &actor, &account, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// What happened to a service-account token, and what was done with it
pub async fn get_account_token_activity(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    Path((_org_id, sa_id, id)): Path<(Uuid, String, String)>,
    Query(query): Query<ActivityQuery>,
) -> Result<Json<ActivityResponse>, TokenError> {
    let (sa_id, id) = (token_id(&sa_id)?, token_id(&id)?);
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    let limit = page_size(query.limit);
    Ok(Json(
        account_tokens::activity(&db, &account, id, limit).await?,
    ))
}

/// List every API token that reaches the organization
pub async fn list_org_tokens(
    OrgAdminFor(ctx, _): ViewsTokenInventory,
    Query(query): Query<InventoryQuery>,
) -> Result<Json<OrgTokenList>, TokenError> {
    let db = establish_connection().await?;
    let tokens = inventory::list(&db, ctx.org.id, &query).await?;
    Ok(Json(OrgTokenList { tokens }))
}

/// What a token did in this organization
pub async fn get_org_token_activity(
    OrgAdminFor(ctx, _): ViewsTokenInventory,
    Path((_org_id, id)): Path<(Uuid, String)>,
    Query(query): Query<ActivityQuery>,
) -> Result<Json<ActivityResponse>, TokenError> {
    let id = token_id(&id)?;
    let db = establish_connection().await?;
    let limit = page_size(query.limit);
    Ok(Json(inventory::activity(&db, ctx.org.id, id, limit).await?))
}

/// End a personal token's reach into this organization
pub async fn revoke_org_grant(
    OrgAdminFor(ctx, _): RevokesTokenGrants,
    _: Session,
    actor: RequestActor,
    Path((_org_id, id)): Path<(Uuid, String)>,
) -> Result<StatusCode, TokenError> {
    let id = token_id(&id)?;
    let db = establish_connection().await?;
    revoke_grant::revoke(&db, &actor, &ctx.org, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ── Trust policies ───────────────────────────────────────────────────────────
//
// Managing an account's trust policies is managing the account: the same
// door (`service_account_manage`), and every mutation session-only.

/// List a service account's trust policies
pub async fn list_trust_policies(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    Path((_org_id, sa_id)): Path<(Uuid, String)>,
) -> Result<Json<TrustPolicyList>, TokenError> {
    let sa_id = token_id(&sa_id)?;
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    let trust_policies = trust_policies::list(&db, &account).await?;
    Ok(Json(TrustPolicyList { trust_policies }))
}

/// Register a trust policy: which GitHub Actions runs may act as the account
pub async fn create_trust_policy(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Path((_org_id, sa_id)): Path<(Uuid, String)>,
    body: Bytes,
) -> Result<(StatusCode, Json<TrustPolicyDto>), TokenError> {
    let sa_id = token_id(&sa_id)?;
    let body: CreatePolicyBody = parse(&body)?;
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    let policy = trust_policies::create(&db, &actor, &account, body).await?;
    Ok((StatusCode::CREATED, Json(policy)))
}

/// Edit a trust policy; `grants` replaces the set
pub async fn update_trust_policy(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Path((_org_id, sa_id, id)): Path<(Uuid, String, String)>,
    body: Bytes,
) -> Result<Json<TrustPolicyDto>, TokenError> {
    let (sa_id, id) = (token_id(&sa_id)?, token_id(&id)?);
    let body: PatchPolicyBody = parse(&body)?;
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    let policy = trust_policies::patch(&db, &actor, &account, id, body).await?;
    Ok(Json(policy))
}

/// Delete a trust policy, ending the tokens it minted
pub async fn delete_trust_policy(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Path((_org_id, sa_id, id)): Path<(Uuid, String, String)>,
) -> Result<StatusCode, TokenError> {
    let (sa_id, id) = (token_id(&sa_id)?, token_id(&id)?);
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    trust_policies::delete(&db, &actor, &account, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ── OIDC issuers and their trust policies ───────────────────────────────────
//
// The same door as an account's GitHub trust policies
// (`service_account_manage`), and every mutation session-only: an issuer is
// what those policies trust, and registering one is part of managing them.

/// List the OIDC issuers whose tokens the organization trusts
pub async fn list_oidc_issuers(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
) -> Result<Json<OidcIssuerList>, TokenError> {
    let db = establish_connection().await?;
    let issuers = oidc_issuers::list(&db, ctx.org.id).await?;
    Ok(Json(OidcIssuerList { issuers }))
}

/// Register an OIDC issuer, and where its signing keys come from
pub async fn create_oidc_issuer(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    body: Bytes,
) -> Result<(StatusCode, Json<OidcIssuerDto>), TokenError> {
    let body: CreateIssuerBody = parse(&body)?;
    let db = establish_connection().await?;
    let issuer = oidc_issuers::create(&db, &actor, ctx.org.id, body).await?;
    Ok((StatusCode::CREATED, Json(issuer)))
}

/// Delete a registered issuer, its trust policies, and the tokens they minted
pub async fn delete_oidc_issuer(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Path((_org_id, id)): Path<(Uuid, String)>,
) -> Result<StatusCode, TokenError> {
    let id = token_id(&id)?;
    let db = establish_connection().await?;
    oidc_issuers::delete(&db, &actor, ctx.org.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// List every OIDC issuer trust policy in the organization, across its service accounts
pub async fn list_org_issuer_policies(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
) -> Result<Json<IssuerTrustPolicyList>, TokenError> {
    let db = establish_connection().await?;
    let trust_policies = issuer_trust_policies::list_org(&db, ctx.org.id).await?;
    Ok(Json(IssuerTrustPolicyList { trust_policies }))
}

/// List a service account's OIDC issuer trust policies
pub async fn list_issuer_policies(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    Path((_org_id, sa_id)): Path<(Uuid, String)>,
) -> Result<Json<IssuerTrustPolicyList>, TokenError> {
    let sa_id = token_id(&sa_id)?;
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    let trust_policies = issuer_trust_policies::list(&db, &account).await?;
    Ok(Json(IssuerTrustPolicyList { trust_policies }))
}

/// Register an OIDC issuer trust policy: which tokens, by their claims, may act as the account
pub async fn create_issuer_policy(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Path((_org_id, sa_id)): Path<(Uuid, String)>,
    body: Bytes,
) -> Result<(StatusCode, Json<IssuerTrustPolicyDto>), TokenError> {
    let sa_id = token_id(&sa_id)?;
    let body: CreateIssuerPolicyBody = parse(&body)?;
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    let policy = issuer_trust_policies::create(&db, &actor, &account, body).await?;
    Ok((StatusCode::CREATED, Json(policy)))
}

/// Edit an OIDC issuer trust policy's grants, or disable it
pub async fn update_issuer_policy(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Path((_org_id, sa_id, id)): Path<(Uuid, String, String)>,
    body: Bytes,
) -> Result<Json<IssuerTrustPolicyDto>, TokenError> {
    let (sa_id, id) = (token_id(&sa_id)?, token_id(&id)?);
    let body: PatchIssuerPolicyBody = parse(&body)?;
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    let policy = issuer_trust_policies::patch(&db, &actor, &account, id, body).await?;
    Ok(Json(policy))
}

/// Delete an OIDC issuer trust policy, ending the tokens it minted
pub async fn delete_issuer_policy(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Path((_org_id, sa_id, id)): Path<(Uuid, String, String)>,
) -> Result<StatusCode, TokenError> {
    let (sa_id, id) = (token_id(&sa_id)?, token_id(&id)?);
    let db = establish_connection().await?;
    let account = accounts::find(&db, ctx.org.id, sa_id).await?;
    issuer_trust_policies::delete(&db, &actor, &account, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read the organization's token policy (the defaults when it set none)
pub async fn get_token_policy(
    OrgAdminFor(ctx, _): ManagesTokenPolicy,
) -> Result<Json<TokenPolicyDto>, TokenError> {
    let db = establish_connection().await?;
    Ok(Json(token_policy::get(&db, ctx.org.id).await?))
}

/// Replace the organization's token policy
pub async fn put_token_policy(
    OrgAdminFor(ctx, _): ManagesTokenPolicy,
    _: Session,
    actor: RequestActor,
    body: Bytes,
) -> Result<Json<TokenPolicyDto>, TokenError> {
    let body: TokenPolicyDto = parse(&body)?;
    let db = establish_connection().await?;
    Ok(Json(token_policy::put(&db, &actor, &ctx.org, body).await?))
}

/// List the org's custom apps that ask for platform actions, and their approval
pub async fn list_oxygen_access(
    OrgAdminFor(ctx, _): ViewsTokenInventory,
    Extension(live): crate::LiveBuildsExt,
) -> Result<Json<AppAccessList>, TokenError> {
    let db = establish_connection().await?;
    let reads = Reads {
        db: &db,
        live: &live,
    };
    Ok(Json(oxygen_access::list(reads, ctx.org.id).await?))
}

/// One custom app's platform access in the org, for the approval page
pub async fn get_oxygen_access(
    OrgAdminFor(ctx, _): ViewsTokenInventory,
    Extension(live): crate::LiveBuildsExt,
    Path((_org_id, app_id)): Path<(Uuid, String)>,
) -> Result<Json<AppAccessDto>, TokenError> {
    let app_id = token_id(&app_id)?;
    let db = establish_connection().await?;
    let reads = Reads {
        db: &db,
        live: &live,
    };
    Ok(Json(oxygen_access::get(reads, ctx.org.id, app_id).await?))
}

/// Approve platform actions a custom app's live build asks for
pub async fn approve_oxygen_access(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    // Which build is live, with the app it is asked for.
    (Extension(live), Path((_org_id, app_id))): (crate::LiveBuildsExt, Path<(Uuid, String)>),
    body: Bytes,
) -> Result<Json<AppAccessDto>, TokenError> {
    let app_id = token_id(&app_id)?;
    let body: ApproveBody = if body.is_empty() {
        ApproveBody::default()
    } else {
        parse(&body)?
    };
    let db = establish_connection().await?;
    let reads = Reads {
        db: &db,
        live: &live,
    };
    Ok(Json(
        oxygen_access::approve(reads, &actor, ctx.org.id, app_id, body).await?,
    ))
}

/// End a custom app's platform access
pub async fn revoke_oxygen_access(
    OrgAdminFor(ctx, _): ManagesServiceAccounts,
    _: Session,
    actor: RequestActor,
    Extension(live): crate::LiveBuildsExt,
    Path((_org_id, app_id)): Path<(Uuid, String)>,
) -> Result<Json<AppAccessDto>, TokenError> {
    let app_id = token_id(&app_id)?;
    let db = establish_connection().await?;
    let reads = Reads {
        db: &db,
        live: &live,
    };
    Ok(Json(
        oxygen_access::revoke(reads, &actor, ctx.org.id, app_id).await?,
    ))
}
