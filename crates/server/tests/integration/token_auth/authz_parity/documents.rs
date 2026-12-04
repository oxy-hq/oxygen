//! Document libraries: the read standing a person holds in an org
//! (`oxy_api_documents::visibility::resolve_standing`), which decides which
//! handbooks, checklists and drafts they see. Visibility belongs to the
//! document, so this is the one door a frontline worker reads documents
//! through, and the one an assume-role session elevates.
//!
//! Asked as the request asks it, with the caller built from the user row.

use entity::users;
use oxy_api_documents::visibility::{ReadStanding, Reader, resolve_standing};
use oxy_auth::types::AuthenticatedUser;
use sea_orm::EntityTrait;

use super::seed::{ORG, OTHER_ORG, PERSONAS, STORE_A, STORE_B};
use super::{Snapshot, World, put};

pub(super) async fn cells(world: &World, snap: &mut Snapshot) {
    // A deleted user is refused at authentication before this is asked
    // (`store_ops`' gate cells and every `/api` cell show where).
    for p in PERSONAS.iter().filter(|p| !p.deleted) {
        let user = users::Entity::find_by_id(p.user_id())
            .one(&world.db)
            .await
            .expect("read persona")
            .expect("persona seeded");
        let user = AuthenticatedUser::from(user);
        for (action, org) in [
            ("read standing", ORG),
            ("read standing other org", OTHER_ORG),
        ] {
            let standing = match resolve_standing(&world.db, Reader::from(&user), org).await {
                Ok(standing) => render(&standing),
                Err(e) => format!("error {e}"),
            };
            put(snap, "documents", p.key, action, standing);
        }
    }
}

fn render(standing: &ReadStanding) -> String {
    match standing {
        ReadStanding::Member { is_officer } => format!("member officer={is_officer}"),
        ReadStanding::Frontline {
            locations,
            org_wide,
        } => {
            let places: Vec<&str> = locations
                .iter()
                .map(|id| match *id {
                    id if id == STORE_A => "store_a",
                    id if id == STORE_B => "store_b",
                    _ => "other",
                })
                .collect();
            format!("frontline at={places:?} org_wide={org_wide}")
        }
        ReadStanding::None => "none".to_string(),
    }
}
