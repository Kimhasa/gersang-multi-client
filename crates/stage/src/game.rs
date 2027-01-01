//! A made-up game: small, laid out as the real one, with a few patches.

use std::collections::BTreeMap;
use std::path::Path;
use std::{fs, io};

use crate::lists;

/// Files by their paths in the game folder, with `/` between the parts.
pub type Files = BTreeMap<String, Vec<u8>>;

/// The game, as its full install and its patches make it.
#[derive(Debug, Clone)]
pub struct Game {
    /// The version of the full install.
    pub installed: u32,
    /// What is in the full install. Without the mark, which goes with the version.
    pub install: Files,
    /// What each patch brings, in the order it lies in the bundle.
    pub patches: BTreeMap<u32, Vec<(String, Vec<u8>)>>,
}

/// Where a game folder says its version.
pub const MARK: &str = "Online/vsn.dat";

/// Every folder the real game has at the top of its folder and one below, each with a few
/// files.
const FILES: [(&str, usize); 47] = [
    ("Run.exe", 70_000),
    ("Gersang.exe", 180_000),
    ("AutopatchUpdater.exe", 40_000),
    ("zlib.dll", 9_000),
    ("d3dx9_43.dll", 60_000),
    ("Korean.gts", 30_000),
    ("system.gts", 6_000),
    ("system.gcs", 8_000),
    ("run.ico", 1_200),
    ("GerSangKR.ini", 300),
    ("DLL/sound.dll", 20_000),
    ("DLL/net.dll", 14_000),
    ("XIGNCODE/x3.xem", 25_000),
    ("XIGNCODE/xcorona.xem", 12_000),
    ("Online/PetSetting.dat", 256),
    ("Online/AKinteractive.cfg", 512),
    ("Online/Map/map.gcs", 50_000),
    ("Online/Map/001.gcs", 3_000),
    ("Online/Map/002.gcs", 3_100),
    ("Online/GameSpr/unit.gcs", 40_000),
    ("Online/GameSpr/item.gcs", 21_000),
    ("Online/Interface/main.gcs", 17_000),
    ("Online/Interface/quest.gcs", 900),
    ("Assets/version.txt", 40),
    ("Assets/Config/Option.dat", 700),
    ("Assets/Config/Favorites/ContentFavorites.dat", 0),
    ("Assets/Data/Table/item.tbl", 90_000),
    ("Assets/Data/Table/skill.tbl", 45_000),
    ("Assets/Data/Table/npc.tbl", 10_000),
    ("Assets/Shaders/water.fx", 2_000),
    ("Assets/Shaders/light.fx", 2_100),
    ("Assets/Sounds/BGM/town.gbm", 150_000),
    ("Assets/Sounds/BGM/field.gbm", 120_000),
    ("Assets/Sounds/hit.wav", 8_000),
    ("Assets/Textures/Objects/00-s(3x3).AGF", 23_502),
    ("Assets/Textures/Objects/01-s(3x3).AGF", 12_345),
    ("Assets/Textures/Objects/02.AGF", 1),
    ("Assets/Textures/Effect/fire.AGF", 33_000),
    ("Assets/Textures/Effect/ice.AGF", 31_000),
    ("Assets/Textures/Effect/wind.AGF", 65_536),
    ("Assets/Textures/UI/a.AGF", 5_000),
    ("Assets/Textures/UI/b.AGF", 5_001),
    ("Assets/Textures/UI/c.AGF", 5_002),
    ("Assets/Textures/UI/d.AGF", 5_003),
    ("Assets/Textures/UI/e.AGF", 5_004),
    ("Assets/Textures/UI/f.AGF", 5_005),
    ("Assets/Textures/UI/g.AGF", 5_006),
];

impl Default for Game {
    fn default() -> Game {
        Game::new()
    }
}

impl Game {
    /// The game installed as 34800, with a patch before that and three after it. There is no
    /// 34802, as numbers are left out now and then.
    pub fn new() -> Game {
        let install = FILES.iter().map(|(path, len)| (path.to_string(), contents(path, 34_800, *len))).collect();
        let mut game = Game { installed: 34_800, install, patches: BTreeMap::new() };
        game.patches
            .insert(34_799, game.install.clone().into_iter().filter(|(path, _)| path.ends_with(".tbl")).collect());
        game.patches.insert(34_800, vec![game.installed_file("Gersang.exe"), game.installed_file("Korean.gts")]);
        game.patch(
            34_801,
            &[("Gersang.exe", 181_000), ("Assets/Data/Table/item.tbl", 91_000), ("Online/Map/003.gcs", 3_200)],
        );
        game.patch(
            34_803,
            &[
                ("Assets/Data/Table/item.tbl", 92_000),
                ("Gersang.exe", 182_000),
                ("gersang.gcs", 4_000),
                // The same file as `Online/Map/map.gcs`, as far as Windows is concerned.
                ("Online/map/map.gcs", 51_000),
                ("Assets/Textures/Effect/fire.AGF", 34_000),
                ("Assets/Textures/New/first.AGF", 7_000),
            ],
        );
        game.patch(
            34_804,
            &[
                ("Assets/Sounds/BGM/town.gbm", 151_000),
                ("Gersang.exe", 183_000),
                ("Korean.gts", 31_000),
                ("Assets/Textures/Objects/02.AGF", 0),
                ("Assets/Textures/Effect/fire.AGF", 34_000),
            ],
        );
        game
    }

    fn installed_file(&self, path: &str) -> (String, Vec<u8>) {
        (path.to_owned(), self.install[path].clone())
    }

    /// Adds a patch that brings made-up files of these lengths.
    pub fn patch(&mut self, version: u32, files: &[(&str, usize)]) {
        let files = files.iter().map(|(path, len)| (path.to_string(), contents(path, version, *len))).collect();
        self.patches.insert(version, files);
    }

    pub fn latest(&self) -> u32 {
        self.patches.keys().next_back().copied().unwrap_or(0).max(self.installed)
    }

    /// Everything a game folder of `version` holds, the mark as well. Of a version before
    /// that of the full install the files are those of the install: what was in place of the
    /// ones that were patched since is nowhere to be had, as with the real game.
    pub fn at(&self, version: u32) -> Files {
        let mut files = self.install.clone();
        let later = self.patches.range(self.installed + 1..).take_while(|(number, _)| **number <= version);
        for (_, patch) in later {
            for (path, bytes) in patch {
                // A new launcher comes under another name than the one it is used by.
                let path = if path == "run2.exe" { "Run.exe" } else { path };
                // A path that differs only in case is the same file, under the name it has.
                let known = files.keys().find(|known| known.eq_ignore_ascii_case(path)).cloned();
                let path = known.unwrap_or_else(|| settle_folders(&files, path));
                files.insert(path, bytes.clone());
            }
        }
        files.insert(MARK.to_owned(), lists::mark(version).to_vec());
        files
    }

    /// Makes a game folder of `version`.
    pub fn write(&self, version: u32, dir: &Path) -> io::Result<()> {
        for (path, bytes) in self.at(version) {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().expect("it is in the folder"))?;
            fs::write(path, bytes)?;
        }
        Ok(())
    }
}

/// `path` with its folders in the letters they have in `files`.
fn settle_folders(files: &Files, path: &str) -> String {
    let mut path = path.to_owned();
    let ends: Vec<usize> = path.match_indices('/').map(|(at, _)| at).collect();
    for end in ends {
        let known = files.keys().find(|known| {
            known.len() > end
                && known.as_bytes()[end] == b'/'
                && known.is_char_boundary(end)
                && known[..end].eq_ignore_ascii_case(&path[..end])
        });
        if let Some(known) = known {
            path.replace_range(..end, &known[..end]);
        }
    }
    path
}

/// Contents made up for a file: always the same for one path and version, and about as hard
/// to pack as those of the game.
pub fn contents(path: &str, version: u32, len: usize) -> Vec<u8> {
    let mut state = u64::from(crc32fast::hash(path.as_bytes())) << 32 | u64::from(version) << 8 | 1;
    let mut bytes = Vec::with_capacity(len + 16);
    while bytes.len() < len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        // One half cannot be packed at all, and the other to nearly nothing.
        bytes.extend(state.to_le_bytes());
        bytes.extend([(state >> 60) as u8; 8]);
    }
    bytes.truncate(len);
    bytes
}
