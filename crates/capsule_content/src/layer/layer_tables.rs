use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::Path;

use toml::{Table, Value};

use super::{DefinitionKey, LayerError};
use crate::definition::DefinitionKind;
use crate::definition::common::DefinitionId;
use crate::folder::ContentFolder;

pub(super) const DEFINITION_EXTENSION: &str = "toml";
pub(super) const SCRIPT_EXTENSION: &str = "rhai";
const LANGUAGES: &str = "languages";
/// Field that receives the script stored next to a definition.
pub const SCRIPT_FIELD: &str = "script";

/// Definitions that come from one place.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Layer {
    /// Name shown in messages.
    pub name: String,
    /// The definitions.
    pub definitions: BTreeMap<DefinitionKey, Table>,
}

impl Layer {
    /// An empty layer.
    #[must_use]
    pub const fn new(name: String) -> Self {
        Self {
            name,
            definitions: BTreeMap::new(),
        }
    }

    /// Reads the files `<kind>/<id>.toml` of a folder.
    ///
    /// The file `<kind>/<id>.rhai` is the `script` field of the definition, and can come alone.
    /// Each section of `texts/languages/<language>.toml` adds translations to a text definition.
    ///
    /// # Errors
    /// Fails when a folder is not a kind of definition, or a file is unreadable or not valid TOML.
    pub fn read(name: String, folder: impl Into<ContentFolder>) -> Result<Self, LayerError> {
        let mut layer = Self::new(name);
        for (kind, folder) in kind_folders(&folder.into())? {
            layer.read_kind(kind, &folder)?;
        }
        Ok(layer)
    }

    /// Names the definitions of a folder, reading only the files that hold several definitions.
    ///
    /// # Errors
    /// Fails when a folder is not a kind of definition or is unreadable, or when a file has no valid name.
    pub fn keys(folder: impl Into<ContentFolder>) -> Result<BTreeSet<DefinitionKey>, LayerError> {
        let mut keys = BTreeSet::new();
        for (kind, folder) in kind_folders(&folder.into())? {
            keys.extend(definition_files(kind, &folder)?.into_iter().map(|file| file.key));
            if kind == DefinitionKind::Text {
                keys.extend(language_texts(&folder)?.into_keys());
            }
        }
        Ok(keys)
    }

    /// Reads only one definition of a folder, which can lack it.
    ///
    /// # Errors
    /// Fails when one of its files is unreadable or not valid TOML.
    pub fn read_definition(
        name: String,
        folder: impl Into<ContentFolder>,
        key: &DefinitionKey,
    ) -> Result<Self, LayerError> {
        let mut layer = Self::new(name);
        let folder = folder.into().join(key.kind.folder());
        for extension in [DEFINITION_EXTENSION, SCRIPT_EXTENSION] {
            let file = format!("{}.{extension}", key.id);
            if folder.contains(&file) {
                let table = read_table(&folder, &file, extension)?;
                layer.definitions.entry(key.clone()).or_default().extend(table);
            }
        }
        if key.kind == DefinitionKind::Text
            && let Some(table) = language_texts(&folder)?.remove(key)
        {
            super::merge(layer.definitions.entry(key.clone()).or_default(), table);
        }
        Ok(layer)
    }

    /// Reads the files `<id>.toml` and `<id>.rhai` of the folder of a kind.
    pub(crate) fn read_kind(
        &mut self,
        kind: DefinitionKind,
        folder: &ContentFolder,
    ) -> Result<(), LayerError> {
        for DefinitionFile { key, name, extension } in definition_files(kind, folder)? {
            let table = read_table(folder, &name, extension)?;
            self.definitions.entry(key).or_default().extend(table);
        }
        if kind == DefinitionKind::Text {
            for (key, table) in language_texts(folder)? {
                super::merge(self.definitions.entry(key).or_default(), table);
            }
        }
        Ok(())
    }
}

/// Turn the sections of each language file into the same tables as `texts/<id>.toml` in mods.
fn language_texts(folder: &ContentFolder) -> Result<BTreeMap<DefinitionKey, Table>, LayerError> {
    let languages = folder.join(LANGUAGES);
    if !languages.exists() {
        return Ok(BTreeMap::new());
    }
    let mut groups = BTreeMap::<DefinitionKey, BTreeMap<String, Table>>::new();
    for file in definition_files(DefinitionKind::Text, &languages)? {
        if file.extension != DEFINITION_EXTENSION {
            continue;
        }
        let language = file.key.id.as_str();
        let table = read_table(&languages, &file.name, file.extension)?;
        let sections: BTreeMap<DefinitionId, BTreeMap<String, String>> =
            super::typed_table(table).map_err(|error| LayerError::Syntax {
                path: languages.path_of(&file.name),
                source: Box::new(error.into()),
            })?;
        for (id, lines) in sections {
            let key = DefinitionKey {
                kind: DefinitionKind::Text,
                id,
            };
            let group = groups.entry(key).or_default();
            for (name, value) in lines {
                group
                    .entry(name)
                    .or_default()
                    .insert(language.to_owned(), Value::String(value));
            }
        }
    }
    Ok(groups
        .into_iter()
        .map(|(key, group)| {
            let lines = group.into_iter().map(|(name, texts)| (name, Value::Table(texts)));
            (key, lines.collect())
        })
        .collect())
}

/// A file that holds a definition, or its script.
struct DefinitionFile {
    key: DefinitionKey,
    name: String,
    extension: &'static str,
}

/// The files `<id>.toml` and `<id>.rhai` of the folder of a kind.
fn definition_files(kind: DefinitionKind, folder: &ContentFolder) -> Result<Vec<DefinitionFile>, LayerError> {
    let names = folder.files().map_err(|source| LayerError::Unreadable {
        path: folder.path_of(""),
        source,
    })?;
    let mut files = Vec::new();
    for name in names {
        let mut known = [DEFINITION_EXTENSION, SCRIPT_EXTENSION].into_iter();
        let path = Path::new(&name);
        let Some(extension) = known.find(|known| path.extension() == Some(OsStr::new(known))) else {
            continue;
        };
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let id = stem.parse().map_err(|source| LayerError::InvalidName {
            path: folder.path_of(&name),
            source,
        })?;
        files.push(DefinitionFile {
            key: DefinitionKey { kind, id },
            name,
            extension,
        });
    }
    Ok(files)
}

/// The folders of a folder of definitions, each with the kind it is named after.
fn kind_folders(folder: &ContentFolder) -> Result<Vec<(DefinitionKind, ContentFolder)>, LayerError> {
    let names = folder.folders().map_err(|source| LayerError::Unreadable {
        path: folder.path_of(""),
        source,
    })?;
    let named = names.iter().map(|name| match name.parse() {
        Ok(kind) => Ok((kind, folder.join(name))),
        Err(source) => Err(LayerError::UnknownKind {
            path: folder.path_of(name),
            source,
        }),
    });
    named.collect()
}

fn read_table(folder: &ContentFolder, name: &str, extension: &str) -> Result<Table, LayerError> {
    let text = folder.read_text(name).map_err(|source| LayerError::Unreadable {
        path: folder.path_of(name),
        source,
    })?;
    if extension == SCRIPT_EXTENSION {
        return Ok(Table::from_iter([(SCRIPT_FIELD.to_owned(), Value::String(text))]));
    }
    toml::from_str(&text).map_err(|source| LayerError::Syntax {
        path: folder.path_of(name),
        source: Box::new(source),
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::definition::TextDefinition;
    use crate::folder::MemoryFolder;
    use crate::layer::typed_table;

    fn texts(files: &[(&str, &str)]) -> ContentFolder {
        let files = files
            .iter()
            .map(|(name, contents)| (format!("texts/{name}"), contents.as_bytes().to_vec()));
        ContentFolder::Memory(MemoryFolder::new("test".to_owned(), files.collect()))
    }

    #[test]
    fn language_files_keep_definition_keys_and_complete_existing_translations() {
        let folder = texts(&[
            ("interface.toml", "play = { ja = 'プレイ' }"),
            (
                "languages/en.toml",
                "[interface]\nplay = 'Play'\nquit = 'Quit'\n[discs]\nGG4E08 = 'US disc'",
            ),
            ("languages/fr.toml", "[interface]\nplay = 'Jouer'"),
        ]);
        let layer = Layer::read("test".to_owned(), folder.clone()).expect("valid translations");
        let key = |id: &str| DefinitionKey {
            kind: DefinitionKind::Text,
            id: id.parse().expect("a name"),
        };
        let interface = key("interface");
        let keys = Layer::keys(folder.clone()).expect("valid sections");
        assert_eq!(keys, BTreeSet::from([interface.clone(), key("discs")]));
        for key in keys {
            let one = Layer::read_definition("test".to_owned(), folder.clone(), &key).expect("one section");
            assert_eq!(one.definitions.len(), 1);
            assert_eq!(one.definitions[&key], layer.definitions[&key]);
        }
        let lines: TextDefinition = typed_table(layer.definitions[&interface].clone()).expect("text lines");
        let play = &lines.0["play"];
        assert_eq!(play.in_languages(["ja"]), Some("プレイ"));
        assert_eq!(play.in_languages(["fr"]), Some("Jouer"));
        assert_eq!(lines.0["quit"].in_languages(["fr"]), Some("Quit"));
    }

    #[test]
    fn a_bad_translation_names_its_language_file() {
        let folder = texts(&[("languages/fr.toml", "[interface]\nplay = 123")]);
        let error = Layer::read("test".to_owned(), folder).expect_err("a string is required");
        assert!(
            matches!(error, LayerError::Syntax { path, .. } if path.ends_with("texts/languages/fr.toml"))
        );
    }

    #[test]
    fn a_script_is_a_field_of_its_definition() {
        let folder = std::env::temp_dir().join(format!("capsule_layer_{}", std::process::id()));
        let screens = folder.join(DefinitionKind::Screen.folder());
        fs::create_dir_all(&screens).expect("a folder");
        fs::write(screens.join("title.toml"), "[values]\nwait = 3").expect("a definition");
        fs::write(screens.join("title.rhai"), "fn update(screen) {}").expect("a script");
        let layer = Layer::read("test".to_owned(), &folder);
        let key = |id: &str| DefinitionKey {
            kind: DefinitionKind::Screen,
            id: id.parse().expect("a name"),
        };
        let one = |id| Layer::read_definition("test".to_owned(), &folder, &key(id)).expect("a valid layer");
        assert_eq!(one("title"), *layer.as_ref().expect("a valid layer"));
        assert!(one("garage").definitions.is_empty());
        let keys = Layer::keys(&folder).expect("valid names");
        assert_eq!(keys, BTreeSet::from([key("title")]));
        fs::remove_dir_all(&folder).expect("the folder is removed");
        let layer = layer.expect("a valid layer");
        let table = layer.definitions.values().next().expect("a definition");
        assert_eq!(table[SCRIPT_FIELD].as_str(), Some("fn update(screen) {}"));
        assert!(table.contains_key("values"));
    }
}
