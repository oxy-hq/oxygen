use crate::types::InteractivityPayload;
use oxy_platform::db::establish_connection;
use oxy_shared::errors::OxyError;
use oxy_slack::installations::InstallationsService;
use oxy_slack::user_links::UserLinksService;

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
