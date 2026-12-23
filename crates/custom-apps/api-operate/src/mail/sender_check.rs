//! Whether mail from a sender a person is about to allow would still be held:
//! a sender is delivered only when its domain's DMARC check passes, and a domain
//! that publishes no DMARC record never passes one.

use axum::Json;
use axum::extract::{Path, Query};
use oxy_authn::types::AppPublishTokenAuth;
use oxy_custom_apps::custom_domains::dns::{DohResolver, LookupError, TxtResolver};
use oxy_surface_core::audit::RequestActor;
use serde::Serialize;
use uuid::Uuid;

use super::senders::{AddSender, checked};
use super::{MailQuery, admitted, marker_of};
use crate::environment_scope::{self, ScopeError};

/// The most parent domains asked about.
const MAX_LOOKUPS: usize = 5;

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct SenderCheck {
    pub warning: Option<SenderWarning>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct SenderWarning {
    pub code: &'static str,
    pub message: String,
}

/// `POST /{id}/mail/senders/check?environment=`. Reads public DNS and changes
/// nothing. A lookup that fails warns of nothing.
pub async fn check_sender(
    (Path(id), Query(q)): (Path<Uuid>, Query<MailQuery>),
    actor: RequestActor,
    marker: Option<axum::Extension<AppPublishTokenAuth>>,
    Json(body): Json<AddSender>,
) -> Result<Json<SenderCheck>, ScopeError> {
    let db = environment_scope::connect().await?;
    let who = (&actor, marker_of(&marker));
    admitted(&db, (id, q.environment.as_deref()), who).await?;
    let pattern = checked(&body.pattern)?;
    let domain = pattern.rsplit('@').next().unwrap_or_default().to_string();
    let warning = match publishes_dmarc(&DohResolver::from_env(), &domain).await {
        Ok(true) => None,
        Ok(false) => Some(SenderWarning {
            code: "no_dmarc",
            message: format!(
                "{domain} does not publish a DMARC record, so its mail cannot be verified \
                 and will still be held"
            ),
        }),
        Err(e) => {
            tracing::warn!(error = %e, "mail in: a sender's domain could not be checked");
            None
        }
    };
    Ok(Json(SenderCheck { warning }))
}

/// Whether `domain`, or a domain above it, has a DMARC record: a receiver falls
/// back to the organisation's.
async fn publishes_dmarc(dns: &dyn TxtResolver, domain: &str) -> Result<bool, LookupError> {
    let labels: Vec<&str> = domain.split('.').collect();
    let highest = labels.len().saturating_sub(1).max(1);
    for from in (0..highest).take(MAX_LOOKUPS) {
        let name = format!("_dmarc.{}", labels[from..].join("."));
        let found = dns.txt(&name).await?;
        if found.iter().any(|txt| txt.trim().starts_with("v=DMARC1")) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    struct Records {
        at: &'static str,
        asked: Mutex<Vec<String>>,
    }

    #[async_trait::async_trait]
    impl TxtResolver for Records {
        async fn txt(&self, name: &str) -> Result<Vec<String>, LookupError> {
            self.asked.lock().unwrap().push(name.to_string());
            Ok(match name == self.at {
                true => vec!["v=DMARC1; p=none".into()],
                false => vec!["v=spf1 -all".into()],
            })
        }
    }

    async fn asked(at: &'static str, domain: &str) -> (bool, Vec<String>) {
        let records = Records {
            at,
            asked: Mutex::default(),
        };
        let found = publishes_dmarc(&records, domain).await.unwrap();
        (found, records.asked.into_inner().unwrap())
    }

    #[tokio::test]
    async fn a_domain_is_checked_with_the_ones_above_it_but_not_the_top() {
        let (found, names) = asked("_dmarc.vendor.com", "mail.eu.vendor.com").await;
        assert!(found);
        assert_eq!(
            names,
            [
                "_dmarc.mail.eu.vendor.com",
                "_dmarc.eu.vendor.com",
                "_dmarc.vendor.com"
            ]
        );
        let (found, names) = asked("_dmarc.com", "vendor.com").await;
        assert!(!found, "a top-level record is nobody's own");
        assert_eq!(names, ["_dmarc.vendor.com"]);
    }
}
