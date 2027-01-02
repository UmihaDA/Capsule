use std::path::PathBuf;

use capsule_content::modification::ContentChoices;
use capsule_disc::image::{DiscImage, DiscImageError};
use egui::{OpenUrl, Ui};
use tracing::info;

use crate::activity::GameSession;
use crate::interface::InterfaceTexts;
use crate::launcher::{DiscQuestion, Launcher};

/// Redump SHA-1 values for the full, unmodified GameCube images.
const EDITIONS: [(&str, &str); 3] = [
    ("GG4E08", "DFE963E5070B9BEC02BBBEFBA3F038B04DAC953E"),
    ("GG4J08", "1B413F219A47E6B3E862A3F7A469A046E88BE893"),
    ("GG4P08", "A94DF10304E6A18827C7325169E9ACE117F17A00"),
];
const ISSUE_FORM: &str = "https://github.com/UmihaDA/Capsule/issues/new";

pub(super) fn supported(id: &str) -> bool {
    EDITIONS.iter().any(|&(edition, _)| id == edition)
}

pub(super) fn known(id: &str, checksum: Option<&str>) -> bool {
    EDITIONS
        .iter()
        .any(|&(edition, expected)| id == edition && checksum == Some(expected))
}

/// The game that waits for consent, retaining the very image that was checked.
#[derive(Debug)]
pub(super) struct WaitingDisc {
    pub(super) disc: PathBuf,
    pub(super) choices: ContentChoices,
    pub(super) session: Box<GameSession>,
    pub(super) warning: DiscWarning,
}

/// Reporting is a separate choice for each unrecognised image.
#[derive(Debug)]
pub(super) struct DiscWarning {
    id: String,
    checksum: Option<String>,
    page: DiscQuestion,
}

impl DiscWarning {
    pub(super) fn check(image: &DiscImage) -> Result<Option<Self>, DiscImageError> {
        let warning = Self::compare(image.game_id(), image.checksum()?);
        if warning.is_none() {
            info!(edition = image.game_id(), "disc checksum verified");
        }
        Ok(warning)
    }

    fn compare(id: &str, checksum: Option<String>) -> Option<Self> {
        if known(id, checksum.as_deref()) {
            return None;
        }
        Some(Self {
            id: id.to_owned(),
            checksum,
            page: DiscQuestion::default(),
        })
    }

    /// Only the two values shown in the dialog are included in the draft.
    fn draft(&self) -> Option<String> {
        let checksum = self.checksum.as_ref()?;
        if !self.page.report || !self.id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
            return None;
        }
        Some(format!(
            "{ISSUE_FORM}?title=Unknown%20disc%20checksum%20{}&body=Disc%20ID%20{}%0ASHA-1%20{checksum}",
            self.id, self.id
        ))
    }

    pub(super) fn show(&mut self, launcher: &Launcher, ui: &Ui, texts: &InterfaceTexts) -> Option<bool> {
        let accepted = self.page.show(
            launcher.disc_page(ui),
            ui,
            texts,
            &self.id,
            self.checksum.as_deref(),
        )?;
        if accepted && let Some(url) = self.draft() {
            ui.ctx().open_url(OpenUrl::new_tab(url));
        }
        Some(accepted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_checksum_must_belong_to_the_right_edition() {
        for (edition, checksum) in EDITIONS {
            assert!(DiscWarning::compare(edition, Some(checksum.to_owned())).is_none());
        }
        assert!(DiscWarning::compare("GG4E08", Some(EDITIONS[1].1.to_owned())).is_some());
    }

    #[test]
    fn a_draft_needs_a_checksum_and_explicit_consent_each_time() {
        let id = "GG4E08";
        let digest = "0".repeat(40);
        let ask = || DiscWarning::compare(id, Some(digest.clone())).expect("a modified image");
        let mut warning = ask();
        assert!(warning.draft().is_none());
        warning.page.report = true;
        let draft = warning.draft().expect("a draft");
        assert!(draft.starts_with(ISSUE_FORM) && draft.ends_with(&digest));
        assert!(ask().draft().is_none());
        let mut extracted = DiscWarning::compare(id, None).expect("an extracted disc");
        extracted.page.report = true;
        assert!(extracted.draft().is_none());
    }
}
