pub mod archive_policy;
pub mod infrai_client;

use std::path::Path;

use archive_policy::{ArchivePlan, ArtefactKind};
use infrai_client::{InfraiClient, InfraiError};

#[derive(Debug)]
pub struct SessionHandoff {
    pub room: String,
    pub room_token: String,
    pub object_key: String,
}

pub async fn open_and_archive(
    client: &InfraiClient,
    bucket: &str,
    campaign: &str,
    identity: &str,
    kind: ArtefactKind,
    artefact: &Path,
) -> Result<SessionHandoff, InfraiError> {
    let plan = ArchivePlan::new(campaign, kind, artefact)?;
    client.create_bucket(bucket).await?;
    client.create_room(&plan.room).await?;
    let room_token = client.issue_room_token(&plan.room, identity).await?;
    let upload_url = client
        .presign_put(bucket, &plan.object_key, plan.content_type, plan.byte_len)
        .await?;
    client.upload_signed(&upload_url, plan.content_type, artefact).await?;

    Ok(SessionHandoff {
        room: plan.room,
        room_token,
        object_key: plan.object_key,
    })
}

