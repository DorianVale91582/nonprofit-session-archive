use std::path::Path;

use nonprofit_session_archive::{
    archive_policy::ArtefactKind, infrai_client::InfraiClient, open_and_archive,
};

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("session-archive: {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let campaign = args.next().ok_or("missing CAMPAIGN")?;
    let identity = args.next().ok_or("missing IDENTITY")?;
    let kind = ArtefactKind::parse(&args.next().ok_or("missing KIND")?)?;
    let path = args.next().ok_or("missing ARTEFACT_PATH")?;
    if args.next().is_some() {
        return Err("usage: session_archive CAMPAIGN IDENTITY KIND ARTEFACT_PATH".into());
    }

    let client = InfraiClient::from_env()?;
    let result = open_and_archive(
        &client,
        "nonprofit-session-artefacts",
        &campaign,
        &identity,
        kind,
        Path::new(&path),
    )
    .await?;

    println!("room={}", result.room);
    println!("room_token={}", result.room_token);
    println!("object_key={}", result.object_key);
    Ok(())
}

