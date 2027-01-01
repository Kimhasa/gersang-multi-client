//! What a game folder is known by.

use std::path::Path;

use crate::version::MARK;

/// The launcher. The game is started through it.
pub const LAUNCHER: &str = "Run.exe";
/// The game itself.
pub const GAME: &str = "Gersang.exe";
/// The launcher as some patches deliver it. What becomes of it is up to the official
/// launcher: the full install has the same bytes as [`LAUNCHER`] and no file of this name.
pub const NEXT_LAUNCHER: &str = "run2.exe";
/// The official program that patches a game folder.
pub const PATCHER: &str = "AutopatchUpdater.exe";

/// The programs that run out of a game folder.
pub const PROGRAMS: [&str; 4] = [GAME, LAUNCHER, NEXT_LAUNCHER, PATCHER];

/// What a game folder has to have. The first that is missing is what the folder is turned
/// down for.
const NEEDED: [(&str, bool); 3] = [(LAUNCHER, false), ("Online/Map", true), (MARK, false)];

/// What `dir` lacks of a game folder, relative to it. `None` where it is one.
pub fn missing_in(dir: &Path) -> Option<&'static str> {
    NEEDED
        .iter()
        .find(|(name, folder)| {
            let path = dir.join(name);
            if *folder { !path.is_dir() } else { !path.is_file() }
        })
        .map(|(name, _)| *name)
}

/// Whether `dir` is a folder of the game.
pub fn is_game_folder(dir: &Path) -> bool {
    missing_in(dir).is_none()
}
