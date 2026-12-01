use crate::services::installations::InstallationsService;
use crate::services::user_links::UserLinksService;
use crate::types::InteractivityPayload;
use oxy_platform::db::establish_connection;
use oxy_shared::errors::OxyError;

pub async fn handle(payload: &InteractivityPayload) -> Result<(), OxyError> {
    let db = establish_connection().await?;
    let Some(inst) = InstallationsService::find_active_by_team(&db, &payload.team.id).await? else {
        return Ok(());
    };
    let Some(link) = UserLinksService::find(&db, inst.id, &payload.user.id).await? else {
        return Ok(());
    };
    UserLinksService::delete(&db, link.id).await?;
    Ok(())
}
