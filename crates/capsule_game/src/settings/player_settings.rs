use std::path::{Path, PathBuf};

use capsule_content::definition::common::DefinitionId;
use capsule_content::library::ContentLibrary;
use capsule_content::modification::ContentChoices;
use capsule_screen::saved::SaveNumber;
use serde::{Deserialize, Serialize};

use super::text_file::{read_text, write_text};
use super::{DisplaySettings, OnlineSettings, SettingsError, SoundSettings};
use crate::battle::{BattleSetup, PLAYER_TEAM, UnitChoice};

/// What the game remembers from one start to the next.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerSettings {
    /// Disc image of the player.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disc: Option<PathBuf>,
    /// Images, folders and archives to offer on the next change of edition.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub disc_sources: Vec<PathBuf>,
    /// Languages the player prefers, or nothing for those of the system.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub languages: Vec<String>,
    /// Save the player plays with.
    pub save: SaveNumber,
    /// How the game is shown.
    pub display: DisplaySettings,
    /// How loud it is.
    pub sound: SoundSettings,
    /// How the player meets those of other computers.
    pub online: OnlineSettings,
    /// What the player has turned on or off.
    pub content: ContentChoices,
    /// Last battle.
    pub battle: SavedBattle,
}

/// Choices of the last battle.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedBattle {
    /// Place of the battle.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<DefinitionId>,
    /// The borgs, the player's first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub units: Vec<UnitChoice>,
}

impl SavedBattle {
    /// Puts the choices the content still has in a battle.
    pub fn restore(&self, setup: &mut BattleSetup, library: &ContentLibrary) {
        let units: Vec<_> = self
            .units
            .iter()
            .filter_map(|unit| unit.clone().known(library))
            .collect();
        if units.first().is_some_and(|unit| unit.team == PLAYER_TEAM) {
            setup.units = units;
        }
        let known = |stage: &&DefinitionId| library.stages.contains_key(*stage);
        if let Some(stage) = self.stage.as_ref().filter(known) {
            setup.stage = stage.clone();
        }
    }
}

impl From<&BattleSetup> for SavedBattle {
    fn from(setup: &BattleSetup) -> Self {
        Self {
            stage: Some(setup.stage.clone()),
            units: setup.units.clone(),
        }
    }
}

impl PlayerSettings {
    /// Languages of the player, or else those of the system, the favourite one first.
    #[must_use]
    pub fn preferred_languages(&self) -> Vec<String> {
        if self.languages.is_empty() {
            return sys_locale::get_locales()
                .map(|locale| language(&locale))
                .collect();
        }
        self.languages.clone()
    }

    /// Reads the settings, which are empty before the first start.
    ///
    /// # Errors
    /// Fails when the file is unreadable or not valid.
    pub fn read(path: &Path) -> Result<Self, SettingsError> {
        read_text(path)
    }

    /// Writes the settings.
    ///
    /// # Errors
    /// Fails when the file cannot be written.
    pub fn write(&self, path: &Path) -> Result<(), SettingsError> {
        write_text(path, self)
    }
}

/// Language of a locale such as `fr-FR`.
fn language(locale: &str) -> String {
    locale.split(['-', '_']).next().unwrap_or_default().to_lowercase()
}

#[cfg(test)]
mod tests {
    use capsule_content::definition::ServiceServer;

    use super::*;

    #[test]
    fn the_country_of_a_locale_is_dropped() {
        assert_eq!(language("fr-FR"), "fr");
        assert_eq!(language("JA_jp"), "ja");
    }

    #[test]
    fn settings_are_the_same_once_read_back() {
        let settings = PlayerSettings {
            disc: Some(PathBuf::from("disc.iso")),
            disc_sources: vec!["disc.iso".into(), "collection.zip".into()],
            languages: vec!["fr".to_owned()],
            save: SaveNumber::try_from(2).expect("a number"),
            display: DisplaySettings {
                full_screen: true,
                ..DisplaySettings::default()
            },
            sound: SoundSettings { volume: 40 },
            online: OnlineSettings {
                relays: Some(vec!["https://relay.test".to_owned()]),
                directory: Some("https://names.test".to_owned()),
                server: Some(ServiceServer {
                    key: "0a1b".to_owned(),
                    places: vec!["203.0.113.7:4000".to_owned()],
                }),
            },
            content: ContentChoices {
                modifications: [("wide".parse().expect("an identifier"), true)].into(),
                ..ContentChoices::default()
            },
            battle: SavedBattle {
                stage: None,
                units: vec![UnitChoice {
                    colour: Some("gold".to_owned()),
                    ..UnitChoice::new("pl0000".parse().expect("an identifier"), PLAYER_TEAM)
                }],
            },
        };
        let text = toml::to_string_pretty(&settings).expect("text");
        assert_eq!(toml::from_str::<PlayerSettings>(&text), Ok(settings));
    }
}
