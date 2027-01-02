use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use tracing::{info, warn};

use super::placing_error::{unreadable, unwritable};
use super::{GameFolder, PlacingError, UpdateLock, UpdatePlan};
use crate::release::{VERSION_FILE, VersionNumber, write_whole};

impl GameFolder {
    /// Puts the files that wait where they belong, or leaves the game as it is.
    ///
    /// What is being done is written first.
    /// So a computer that stops in the middle finds its way back when the game starts again.
    ///
    /// # Errors
    /// Fails when a file is missing or cannot be moved.
    pub fn place(&self, _lock: &UpdateLock, plan: &UpdatePlan) -> Result<(), PlacingError> {
        let mut plan = plan.clone();
        plan.placed.insert(VERSION_FILE.to_owned());
        let mut waiting = plan.placed.iter().map(|name| self.waiting(name));
        if let Some(path) = waiting.find(|path| !path.is_file()) {
            return Err(PlacingError::Gone { path });
        }
        #[cfg(unix)]
        if let Some(next) = self.waiting_release()?
            && plan.placed.contains(&next.program)
        {
            self.prepare_program(&plan.program, &next.program)?;
        }
        // What an older release has left there would be taken for the files of this one.
        if let Some(path) = self.remove_former(&plan.program).into_iter().next() {
            return Err(PlacingError::Occupied { path });
        }
        let written = toml::to_string(&plan)?;
        write_whole(&self.plan(), written.as_bytes()).map_err(unwritable(self.plan()))?;
        let names = plan.names();
        if let Err(error) = names.iter().try_for_each(|name| self.replace(&plan, name)) {
            self.undo(&plan)?;
            return Err(error);
        }
        let ended = fs::remove_file(self.plan());
        if let Err(error) = ended {
            self.undo(&plan)?;
            return Err(unwritable(self.plan())(error));
        }
        for name in &plan.removed {
            self.remove_empty_folders(name);
        }
        self.remove_waiting();
        Ok(())
    }

    /// Downloads are ordinary files. Only the program needs its execute permissions back.
    #[cfg(unix)]
    fn prepare_program(&self, program: &str, next: &str) -> Result<(), PlacingError> {
        use std::os::unix::fs::PermissionsExt as _;

        const ACCESS_BITS: u32 = 0o777;
        const OWNER_ACCESS: u32 = 0o700;
        const OWNER_EXECUTE: u32 = 0o100;
        let current = self.file(program);
        let mode = match fs::metadata(&current) {
            Ok(metadata) => metadata.permissions().mode() & ACCESS_BITS,
            Err(error) if error.kind() == io::ErrorKind::NotFound => OWNER_ACCESS,
            Err(error) => return Err(unreadable(current)(error)),
        };
        let waiting = self.waiting(next);
        let permissions = fs::Permissions::from_mode(mode | OWNER_EXECUTE);
        fs::set_permissions(&waiting, permissions).map_err(unwritable(waiting))
    }

    /// Gives back the former release when the computer has stopped while the next one was being placed.
    ///
    /// It tells whether it has, the program that is running being then another one than the one of the folder.
    ///
    /// # Errors
    /// Fails when a file cannot be read or moved, or when another game is changing the folder.
    pub fn recover(&self) -> Result<bool, PlacingError> {
        let path = self.plan();
        if !path.exists() {
            return Ok(false);
        }
        let _lock = UpdateLock::take(self)?;
        let text = fs::read_to_string(&path).map_err(unreadable(path.clone()))?;
        let plan = toml::from_str(&text).map_err(|source| PlacingError::Plan {
            path,
            source: Box::new(source),
        })?;
        self.undo(&plan)?;
        info!("the former release is there again");
        Ok(true)
    }

    /// Whether a release has been downloaded or placed in this folder, and nothing is left in the middle.
    pub(crate) fn has_changed(&self) -> bool {
        self.update_folder().exists() && !self.plan().exists()
    }

    /// Removes what is left of the former release, and of what waits when it is not after a release.
    ///
    /// It tells whether nothing is left, which is not so while the former program is still running.
    pub fn tidy(&self, _lock: &UpdateLock, own: VersionNumber, program: &str) -> bool {
        let waiting = self.waiting_release();
        let waiting = waiting.inspect_err(|error| warn!("what waits is not a release: {error}"));
        // Without its list, what waits is what has already come of a release.
        let is_kept = waiting.is_ok_and(|waiting| waiting.is_none_or(|waiting| waiting.number > own));
        self.remove_former(program).is_empty() && (is_kept || self.remove_waiting())
    }

    /// Removes the files of the former release, and gives what is still there.
    fn remove_former(&self, program: &str) -> Vec<PathBuf> {
        let (folder, program) = (self.former_folder(), self.former_program(program));
        let removed = [
            is_gone(&folder, fs::remove_dir_all(&folder)),
            is_gone(&program, fs::remove_file(&program)),
        ];
        let left = [folder, program].into_iter().zip(removed);
        left.filter(|(_, is_gone)| !is_gone)
            .map(|(path, _)| path)
            .collect()
    }

    /// Removes everything that waits, and tells whether nothing is left.
    fn remove_waiting(&self) -> bool {
        let folders = [self.waiting_folder(), self.parts_folder()];
        folders
            .iter()
            .all(|folder| is_gone(folder, fs::remove_dir_all(folder)))
    }

    /// Puts a file aside, and the next one in its place if there is one.
    fn replace(&self, plan: &UpdatePlan, name: &str) -> Result<(), PlacingError> {
        let own = self.file(name);
        if own.exists() {
            move_file(&own, &self.former(name, &plan.program))?;
        }
        if plan.placed.contains(name) {
            move_file(&self.waiting(name), &own)?;
        }
        Ok(())
    }

    /// Puts every file back where it was, whether it has been moved or not.
    fn undo(&self, plan: &UpdatePlan) -> Result<(), PlacingError> {
        for name in plan.names().into_iter().rev() {
            let (own, waiting) = (self.file(name), self.waiting(name));
            // Everything was waiting when the first file was moved.
            if plan.placed.contains(name) && !waiting.exists() && own.exists() {
                move_file(&own, &waiting)?;
            }
            let former = self.former(name, &plan.program);
            if former.exists() {
                move_file(&former, &own)?;
            }
        }
        fs::remove_file(self.plan()).map_err(unwritable(self.plan()))
    }

    /// Removes the folders of a file that has gone, as long as nothing else is in them.
    fn remove_empty_folders(&self, name: &str) {
        let path = self.file(name);
        let folders = path.ancestors().skip(1);
        for folder in folders.take_while(|folder| *folder != self.root()) {
            // The system refuses to remove one that has something.
            if fs::remove_dir(folder).is_err() {
                return;
            }
        }
    }
}

fn move_file(from: &Path, to: &Path) -> Result<(), PlacingError> {
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder).map_err(unwritable(PathBuf::from(folder)))?;
    }
    fs::rename(from, to).map_err(|source| PlacingError::Unmovable {
        from: from.to_owned(),
        to: to.to_owned(),
        source,
    })
}

/// Whether something that has been removed is not there any more.
fn is_gone(path: &Path, removed: io::Result<()>) -> bool {
    match removed {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Err(error) => {
            warn!("{} is still there: {error}", path.display());
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::{env, process};

    use super::super::UpdatePlan;
    use super::*;
    use crate::release::{FileDigest, Release, ReleasedFile};

    const RETOUCHES: &str = "content/definitions/retouches/title.toml";
    const MUSIC: &str = "content/definitions/soundtracks/garage.toml";
    const FORMER: [(&str, &str); 6] = [
        ("capsule.exe", "program 1"),
        ("content/a.toml", "a 1"),
        ("content/same.toml", "same"),
        ("mods/gone/mod.toml", "gone"),
        (RETOUCHES, "retouches 1"),
        (MUSIC, "music 1"),
    ];
    const NEXT: [(&str, &str); 6] = [
        ("capsule.exe", "program 2"),
        ("content/a.toml", "a 2"),
        ("content/same.toml", "same"),
        ("mods/new/mod.toml", "new"),
        (RETOUCHES, "retouches 2"),
        (MUSIC, "music 2"),
    ];

    fn release(number: &str, files: &[(&str, &str)]) -> Release {
        let file = |(path, text): &(&str, &str)| {
            let file = ReleasedFile {
                size: text.len() as u64,
                packed: 0,
                digest: FileDigest::of(text.as_bytes()),
            };
            ((*path).to_owned(), file)
        };
        Release {
            number: number.parse().expect("a number"),
            platform: "windows-x86_64".parse().expect("a platform"),
            program: "capsule.exe".to_owned(),
            files: files.iter().map(file).collect(),
        }
    }

    /// Everything that is in a folder, but for what is about the next release.
    fn content(game: &GameFolder) -> BTreeMap<String, String> {
        let entries = walkdir::WalkDir::new(game.root());
        let entries = entries
            .into_iter()
            .filter_entry(|entry| entry.path() != game.update_folder());
        let files = entries
            .map(|entry| entry.expect("a file"))
            .filter(|entry| entry.file_type().is_file());
        let files = files.map(|entry| {
            let name = entry
                .path()
                .strip_prefix(game.root())
                .expect("a file of the game");
            let name = name.to_str().expect("a name").replace('\\', "/");
            (name, fs::read_to_string(entry.path()).expect("a text"))
        });
        files.collect()
    }

    struct Copy {
        game: GameFolder,
        own: Release,
        next: Release,
    }

    impl Copy {
        /// A copy of the first release for which the second one waits, and in which the player has changed things.
        fn new(name: &str) -> Self {
            let root = env::temp_dir().join(format!("capsule_placing_{name}_{}", process::id()));
            let copy = Self {
                game: GameFolder::new(root),
                own: release("2026.12.30.1", &FORMER),
                next: release("2026.12.30.2", &NEXT),
            };
            let game = &copy.game;
            for (path, text) in FORMER {
                write_whole(&game.file(path), text.as_bytes()).expect("a file");
            }
            for (path, text) in [
                (MUSIC, "own music"),
                ("mods/own/mod.toml", "own"),
                ("mods/gone/notes", "own"),
            ] {
                write_whole(&game.file(path), text.as_bytes()).expect("a file");
            }
            let list = copy.own.written().expect("a list");
            write_whole(&game.file(VERSION_FILE), list.as_bytes()).expect("a file");
            for (path, text) in NEXT {
                write_whole(&game.waiting(path), text.as_bytes()).expect("a file");
            }
            let list = copy.next.written().expect("a list");
            write_whole(&game.waiting(VERSION_FILE), list.as_bytes()).expect("a file");
            copy
        }

        fn plan(&self) -> UpdatePlan {
            UpdatePlan::between(&self.game, &self.own, &self.next).expect("files that can be read")
        }
    }

    impl Drop for Copy {
        fn drop(&mut self) {
            // Nobody needs it any more, whether it goes or not.
            let _ = fs::remove_dir_all(self.game.root());
        }
    }

    #[test]
    fn a_release_takes_the_place_of_the_former_one_and_leaves_what_the_player_has() {
        let copy = Copy::new("whole");
        let (game, plan) = (&copy.game, copy.plan());
        let placed = ["capsule.exe", "content/a.toml", RETOUCHES, "mods/new/mod.toml"];
        assert!(plan.placed.iter().eq(placed.iter()));
        assert!(plan.removed.iter().eq(["mods/gone/mod.toml"].iter()));

        let lock = UpdateLock::take(game).expect("a folder that nobody changes");
        assert!(matches!(UpdateLock::take(game), Err(PlacingError::Busy { .. })));
        game.place(&lock, &plan).expect("a release that is placed");
        assert_eq!(game.release().expect("a list"), Some(copy.next.clone()));
        let mut expected: BTreeMap<_, _> = NEXT.map(|(path, text)| (path.to_owned(), text.to_owned())).into();
        expected.insert(MUSIC.to_owned(), "own music".to_owned());
        expected.insert("mods/own/mod.toml".to_owned(), "own".to_owned());
        expected.insert("mods/gone/notes".to_owned(), "own".to_owned());
        expected.insert("capsule.old.exe".to_owned(), "program 1".to_owned());
        let mut found = content(game);
        found.remove(VERSION_FILE);
        assert_eq!(found, expected);

        assert!(game.tidy(&lock, copy.next.number, "capsule.exe"));
        expected.remove("capsule.old.exe");
        let mut found = content(game);
        found.remove(VERSION_FILE);
        assert_eq!(found, expected);
        assert!(!game.waiting_folder().exists() && !game.former_folder().exists());
        assert!(!game.recover().expect("nothing to give back"));
    }

    #[cfg(unix)]
    #[test]
    fn an_update_preserves_program_access_without_making_content_executable() {
        use std::os::unix::fs::PermissionsExt as _;

        let copy = Copy::new("program_access");
        let game = &copy.game;
        let program = game.file(&copy.own.program);
        fs::set_permissions(&program, fs::Permissions::from_mode(0o750)).expect("an executable program");
        let lock = UpdateLock::take(game).expect("a folder that nobody changes");
        game.place(&lock, &copy.plan()).expect("a release that is placed");

        let installed = fs::metadata(program).expect("the installed program");
        assert_eq!(installed.permissions().mode() & 0o777, 0o750);
        let content = fs::metadata(game.file("content/a.toml")).expect("a definition");
        assert_eq!(content.permissions().mode() & 0o111, 0);
    }

    #[cfg(unix)]
    #[test]
    fn a_renamed_program_keeps_the_access_of_the_previous_program() {
        use std::os::unix::fs::PermissionsExt as _;

        let mut copy = Copy::new("renamed");
        let game = &copy.game;
        let program = game.file(&copy.own.program);
        fs::set_permissions(program, fs::Permissions::from_mode(0o750)).expect("an executable");
        let renamed = "capsule";
        let previous = std::mem::replace(&mut copy.next.program, renamed.to_owned());
        let file = copy.next.files.remove(&previous).expect("a listed program");
        copy.next.files.insert(renamed.to_owned(), file);
        fs::rename(game.waiting(&previous), game.waiting(renamed)).expect("the next program");
        let list = copy.next.written().expect("a list");
        write_whole(&game.waiting(VERSION_FILE), list.as_bytes()).expect("a file");
        let lock = UpdateLock::take(game).expect("a folder that nobody changes");
        game.place(&lock, &copy.plan()).expect("a release that is placed");
        let installed = fs::metadata(game.file(renamed)).expect("the renamed program");
        assert_eq!(installed.permissions().mode() & 0o777, 0o750);
    }

    #[test]
    fn a_mod_that_a_release_does_not_have_any_more_leaves_no_folder() {
        let copy = Copy::new("mod");
        fs::remove_file(copy.game.file("mods/gone/notes")).expect("a file");
        let lock = UpdateLock::take(&copy.game).expect("a folder that nobody changes");
        copy.game
            .place(&lock, &copy.plan())
            .expect("a release that is placed");
        assert!(!copy.game.file("mods/gone").exists());
        assert!(copy.game.file("mods/own").exists());
    }

    #[test]
    fn a_failure_in_the_middle_gives_everything_back() {
        let copy = Copy::new("failure");
        let (game, plan) = (&copy.game, copy.plan());
        let before = content(game);
        // The player has a file where the release has a folder.
        write_whole(&game.file("mods/new"), b"own").expect("a file");
        let lock = UpdateLock::take(game).expect("a folder that nobody changes");
        let placed = game.place(&lock, &plan);
        assert!(
            matches!(placed, Err(PlacingError::Unwritable { .. })),
            "{placed:?}"
        );
        fs::remove_file(game.file("mods/new")).expect("a file");
        assert_eq!(content(game), before);
        assert!(!game.plan().exists());
        game.place(&lock, &plan).expect("a release that still waits");
        assert_eq!(game.release().expect("a list"), Some(copy.next.clone()));
    }

    #[test]
    fn what_an_older_release_has_left_never_comes_back() {
        let copy = Copy::new("older");
        let (game, plan) = (&copy.game, copy.plan());
        write_whole(&game.file("capsule.old.exe"), b"program 0").expect("a file");
        write_whole(&game.former("content/a.toml", "capsule.exe"), b"a 0").expect("a file");
        write_whole(&game.file("mods/new"), b"own").expect("a file");
        let lock = UpdateLock::take(game).expect("a folder that nobody changes");
        game.place(&lock, &plan)
            .expect_err("a folder that cannot be made");
        let now = content(game);
        assert_eq!(
            (now["capsule.exe"].as_str(), now["content/a.toml"].as_str()),
            ("program 1", "a 1")
        );

        // Something that cannot be removed is where the former program goes.
        let before = content(game);
        fs::create_dir_all(game.file("capsule.old.exe/inside")).expect("a folder");
        let placed = game.place(&lock, &plan);
        assert!(matches!(placed, Err(PlacingError::Occupied { .. })), "{placed:?}");
        assert_eq!(content(game), before);
    }

    #[test]
    fn a_file_that_has_gone_stops_everything_before_it_starts() {
        let copy = Copy::new("missing");
        let before = content(&copy.game);
        fs::remove_file(copy.game.waiting("content/a.toml")).expect("a file");
        let lock = UpdateLock::take(&copy.game).expect("a folder that nobody changes");
        let placed = copy.game.place(&lock, &copy.plan());
        assert!(matches!(placed, Err(PlacingError::Gone { .. })));
        assert_eq!(content(&copy.game), before);
    }

    #[test]
    fn a_computer_that_stops_finds_the_former_release_again() {
        let copy = Copy::new("stopped");
        let (game, mut plan) = (&copy.game, copy.plan());
        let before = content(game);
        plan.placed.insert(VERSION_FILE.to_owned());
        for moved in 0..=plan.names().len() {
            let written = toml::to_string(&plan).expect("a plan");
            write_whole(&game.plan(), written.as_bytes()).expect("a file");
            for name in plan.names().into_iter().take(moved) {
                game.replace(&plan, name).expect("a file that moves");
            }
            // The next file is only half replaced.
            if let Some(name) = plan.names().get(moved).filter(|name| game.file(name).exists()) {
                move_file(&game.file(name), &game.former(name, &plan.program)).expect("a file that moves");
            }
            assert!(game.recover().expect("files that move back"));
            assert_eq!(content(game), before, "{moved}");
        }
        let lock = UpdateLock::take(game).expect("a folder that nobody changes");
        game.place(&lock, &plan).expect("a release that still waits");
        assert_eq!(game.release().expect("a list"), Some(copy.next.clone()));
    }

    #[test]
    fn what_waits_for_later_is_kept() {
        let copy = Copy::new("later");
        let lock = UpdateLock::take(&copy.game).expect("a folder that nobody changes");
        assert!(copy.game.tidy(&lock, copy.own.number, "capsule.exe"));
        assert_eq!(
            copy.game.waiting_release().expect("a list"),
            Some(copy.next.clone())
        );
    }
}
