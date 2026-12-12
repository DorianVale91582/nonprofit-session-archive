use std::path::Path;

use crate::infrai_client::InfraiError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArtefactKind {
    DonorReceipt,
    VolunteerReminder,
    CampaignReport,
}

impl ArtefactKind {
    pub fn parse(value: &str) -> Result<Self, InfraiError> {
        match value {
            "receipt" => Ok(Self::DonorReceipt),
            "reminder" => Ok(Self::VolunteerReminder),
            "report" => Ok(Self::CampaignReport),
            other => Err(InfraiError::Input(format!(
                "unknown artefact kind {other}; use receipt, reminder, or report"
            ))),
        }
    }

    fn storage(self) -> (&'static str, &'static str) {
        match self {
            Self::DonorReceipt => ("donor-receipts", "application/pdf"),
            Self::VolunteerReminder => ("volunteer-reminders", "application/json"),
            Self::CampaignReport => ("campaign-reports", "text/csv"),
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct ArchivePlan {
    pub room: String,
    pub object_key: String,
    pub content_type: &'static str,
    pub byte_len: u64,
}

impl ArchivePlan {
    pub fn new(campaign: &str, kind: ArtefactKind, path: &Path) -> Result<Self, InfraiError> {
        let campaign = safe_segment(campaign)?;
        let filename = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| InfraiError::Input("artefact path needs a UTF-8 filename".into()))?;
        let filename = safe_segment(filename)?;
        let (prefix, content_type) = kind.storage();
        let byte_len = std::fs::metadata(path)?.len();

        Ok(Self {
            room: format!("campaign-{campaign}"),
            object_key: format!("{campaign}/{prefix}/{filename}"),
            content_type,
            byte_len,
        })
    }
}

fn safe_segment(value: &str) -> Result<&str, InfraiError> {
    if !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        Ok(value)
    } else {
        Err(InfraiError::Input(format!(
            "{value:?} must contain only ASCII letters, digits, dot, dash, or underscore"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn donor_receipts_are_routed_to_the_private_receipt_prefix() {
        let file = std::env::temp_dir().join(format!("receipt-{}.pdf", std::process::id()));
        std::fs::write(&file, b"paid: 12500").unwrap();

        let plan = ArchivePlan::new("winter-drive", ArtefactKind::DonorReceipt, &file).unwrap();

        assert_eq!(plan.room, "campaign-winter-drive");
        assert_eq!(
            plan.object_key,
            format!("winter-drive/donor-receipts/receipt-{}.pdf", std::process::id())
        );
        assert_eq!(plan.content_type, "application/pdf");
        assert_eq!(plan.byte_len, 11);
        std::fs::remove_file(file).unwrap();
    }
}

