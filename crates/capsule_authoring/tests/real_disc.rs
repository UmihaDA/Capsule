//! Uses the forms of the editor with the discs named by `CAPSULE_TEST_DISCS`, separated like `PATH`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use capsule_authoring::bench::{NewDefinition, Workbench};
use capsule_authoring::knowledge::{ContentKnowledge, FieldKnowledge};
use capsule_content::definition::DefinitionKind;
use capsule_content::definition::common::DefinitionId;
use capsule_content::definition::form::{FormDefinition, FormField, FormNames};
use capsule_content::layer::{DefinitionKey, Layer, LayerStack, typed_table};
use capsule_content::library::{ContentLayers, ContentLibrary, ContentPaths};
use capsule_content::modification::ContentChoices;
use capsule_content::place::{FieldPlace, FieldStep};
use toml::{Table, Value};

const DISCS_VARIABLE: &str = "CAPSULE_TEST_DISCS";
/// Another folder with the content, instead of the one of the sources.
const ROOT_VARIABLE: &str = "CAPSULE_TEST_ROOT";
const OWN: &str = "mine";

/// The fields that only the definitions of a mod need.
const OWN_FIELDS: [&str; 18] = [
    "borg: sheet.attack_names",
    "borg: sheet.story",
    "commander: face",
    "commander: figure",
    "commander: like",
    "commander: portrait",
    "commander: speaking",
    "commander: versus",
    "condition: place",
    "condition: time",
    "mission: battle.ending.time",
    "mission: battle.ending.time_out",
    "placed_obstacle: group",
    "squad_member: colour",
    "squad_member: level",
    "stage: obstacle_turns.groups",
    "stage: obstacle_turns.ticks",
    "team: energy",
];

type Forms = BTreeMap<DefinitionId, FormDefinition>;

fn disc_paths() -> Vec<ContentPaths> {
    let sources = || Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let root = std::env::var_os(ROOT_VARIABLE).map_or_else(sources, PathBuf::from);
    let discs = std::env::var_os(DISCS_VARIABLE).unwrap_or_default();
    std::env::split_paths(&discs)
        .filter(|disc| !disc.as_os_str().is_empty())
        .map(|disc| ContentPaths {
            content: root.join("content"),
            modifications: Vec::new(),
            disc,
            languages: Vec::new(),
            choices: ContentChoices::default(),
            shared: None,
            carried: Vec::new(),
        })
        .collect()
}

/// A mod that says nothing yet, on top of the game.
fn empty_mod(layers: &ContentLayers) -> Workbench {
    let mut below = LayerStack::default();
    for layer in &layers.layers {
        below.push(layer.clone()).expect("the game goes together");
    }
    Workbench::new(below, Layer::new(OWN.to_owned())).expect("an empty mod")
}

fn forms(bench: &Workbench) -> Forms {
    let keys = bench.keys().filter(|key| key.kind == DefinitionKind::Form);
    let forms = keys.map(|key| {
        let table = bench.table(key).expect("a form").clone();
        (key.id.clone(), typed_table(table).expect("a form"))
    });
    forms.collect()
}

/// What is known of a place in one of several values, whatever has it.
fn known_at<'a>(known: &[&'a FieldKnowledge], place: &FieldPlace) -> Vec<&'a FieldKnowledge> {
    let steps = |known: &&'a FieldKnowledge| {
        place.0.iter().try_fold(*known, |known, step| match step {
            FieldStep::Field(name) => known.field(None, name),
            FieldStep::Item(_) => known.items.as_deref(),
        })
    };
    known.iter().filter_map(steps).collect()
}

/// The fields of the forms, those of the forms inside them included.
struct FormFields<'a> {
    forms: &'a Forms,
    knowledge: &'a ContentKnowledge,
    /// The forms that are done, with the fields that led to them.
    done: BTreeSet<(String, DefinitionId, String)>,
    /// Those that something has wherever its form is used.
    known: BTreeSet<String>,
    /// Those that nothing has in one of the places where its form is used.
    unknown: BTreeSet<String>,
}

/// What the lists are made of, however deep they are.
fn innermost(known: &FieldKnowledge) -> &FieldKnowledge {
    let mut inside = known;
    while let Some(items) = &inside.items {
        inside = items;
    }
    inside
}

impl<'a> FormFields<'a> {
    fn look(
        &mut self,
        name: &DefinitionId,
        form: &FormDefinition,
        known: &[&'a FieldKnowledge],
        id: &DefinitionId,
    ) {
        for field in form.every_field() {
            let place = FormNames::of(id).place(&field.at);
            let owner = field.of.as_ref().and_then(|owner| self.knowledge.of(owner.kind));
            let known = match owner {
                Some(owner) => known_at(&[owner], &place),
                None => known_at(known, &place),
            };
            let told = format!("{name}: {}", field.at);
            if known.is_empty() {
                self.unknown.insert(told);
                continue;
            }
            self.look_inside(&told, field, &known, id);
            self.known.insert(told);
        }
    }

    fn look_inside(
        &mut self,
        path: &str,
        field: &FormField,
        known: &[&'a FieldKnowledge],
        id: &DefinitionId,
    ) {
        let Some(name) = &field.form else {
            return;
        };
        let Some(form) = self.forms.get(name) else {
            self.unknown.insert(format!("{path}: no form {name}"));
            return;
        };
        if !self.done.insert((path.to_owned(), name.clone(), id.to_string())) {
            return;
        }
        let there = known.iter().map(|known| innermost(known));
        let inside: Vec<_> = if field.is_keyed {
            there
                .flat_map(|known| known.fields.values())
                .map(innermost)
                .collect()
        } else {
            there.collect()
        };
        self.look(name, form, &inside, id);
    }
}

#[test]
fn the_forms_only_have_fields_that_something_has() {
    for paths in disc_paths() {
        let bench = empty_mod(&ContentLayers::read(&paths).expect("the disc is supported"));
        let forms = forms(&bench);
        let mut below = bench.below().clone();
        below.push(Layer::new(OWN.to_owned())).expect("an empty mod");
        let mut fields = FormFields {
            forms: &forms,
            knowledge: &ContentKnowledge::learn(&below),
            done: BTreeSet::new(),
            known: BTreeSet::new(),
            unknown: BTreeSet::new(),
        };
        let kinds = forms
            .iter()
            .filter_map(|(name, form)| Some((name, form, form.kind?)));
        for (name, form, kind) in kinds {
            let known = fields.knowledge.of(kind).expect("definitions of the kind");
            let first = bench.keys().find(|key| key.kind == kind).expect("a definition");
            fields.look(name, form, &[known], &first.id);
        }
        let unknown: Vec<_> = fields.unknown.difference(&fields.known).collect();
        assert_eq!(unknown, OWN_FIELDS);
    }
}

/// The names of the texts of a file of the editor.
fn texts(bench: &Workbench, id: &str) -> BTreeSet<String> {
    let key = DefinitionKey {
        kind: DefinitionKind::Text,
        id: id.parse().expect("a name"),
    };
    bench.table(&key).expect("texts").keys().cloned().collect()
}

/// The names of the texts that a form needs, those of the fields and those of what they can have.
fn named_texts(form: &FormDefinition) -> (Vec<String>, Vec<String>) {
    let mut fields: Vec<_> = form.pages.iter().map(|page| page.name.clone()).collect();
    let mut choices = Vec::new();
    for field in form.every_field() {
        let last = field.at.0.iter().rev().find_map(|step| match step {
            FieldStep::Field(name) => Some(name.clone()),
            FieldStep::Item(_) => None,
        });
        fields.extend(field.name.clone().or(last));
        fields.extend(field.items.iter().cloned());
        choices.extend(field.choices.iter().filter_map(|choice| choice.name.clone()));
        choices.extend(field.unit.clone());
        choices.extend(field.seen_on.iter().map(|piece| piece.name.clone()));
    }
    let sorts = form.sorts.iter().flat_map(|sorts| &sorts.each);
    choices.extend(sorts.map(|sort| sort.name.clone().unwrap_or_else(|| sort.value.clone())));
    (fields, choices)
}

#[test]
fn everything_the_forms_show_has_a_text() {
    for paths in disc_paths() {
        let bench = empty_mod(&ContentLayers::read(&paths).expect("the disc is supported"));
        let known = [texts(&bench, "fields"), texts(&bench, "choices")];
        let mut missing = BTreeSet::new();
        for (name, form) in &forms(&bench) {
            let (fields, choices) = named_texts(form);
            missing.extend(
                form.kind
                    .map(|kind| kind.folder().to_owned())
                    .filter(|kind| !known[0].contains(kind)),
            );
            for (needed, known) in [fields, choices].iter().zip(&known) {
                let absent = needed.iter().filter(|text| !known.contains(*text));
                missing.extend(absent.map(|text| format!("{name}: {text}")));
            }
        }
        assert_eq!(missing, BTreeSet::new());
    }
}

#[test]
fn the_game_takes_everything_the_editor_makes() {
    for paths in disc_paths() {
        let mut layers = ContentLayers::read(&paths).expect("the disc is supported");
        let mut bench = empty_mod(&layers);
        let forms = forms(&bench);
        let mut made = Vec::new();
        for form in forms.values() {
            let Some(kind) = form.kind else {
                continue;
            };
            let start = form.start.as_ref();
            let first = bench.keys().find(|key| key.kind == kind).expect("a definition");
            let usual = start.and_then(|start| start.base.clone());
            let must_copy = usual.is_some() || start.is_none();
            let bases = [Some(usual.unwrap_or_else(|| first.id.clone())), None];
            for base in bases.into_iter().filter(|base| base.is_some() || !must_copy) {
                let id = if base.is_some() { "made_copy" } else { "made_new" };
                let definition = NewDefinition {
                    key: DefinitionKey {
                        kind,
                        id: id.parse().expect("a name"),
                    },
                    base,
                    names: Table::from_iter([("en".to_owned(), Value::from("Made"))]),
                };
                let changes = definition.changes(&bench, start);
                bench
                    .apply(&changes)
                    .unwrap_or_else(|error| panic!("{}: {error}", definition.key));
                made.push(definition.key);
            }
        }
        layers.redraft(&OWN.parse().expect("a name"), bench.draft().clone());
        let library = ContentLibrary::assemble(layers, &paths).expect("the game takes them");
        let borgs = made.iter().filter(|key| key.kind == DefinitionKind::Borg);
        assert!(borgs.map(|key| &key.id).all(|id| library.borgs.contains_key(id)));
    }
}
