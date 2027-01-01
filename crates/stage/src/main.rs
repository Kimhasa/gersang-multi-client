//! Makes a folder with a made-up game in it and serves patches for it, to try the app on:
//! `cargo run -p gmc-stage -- <folder> <port>`.
//!
//! The app, built for trying things out, is then given the address that is printed. The
//! programs of the made-up game are copies of this one: started from there, they do nothing
//! but stay until their window is closed, so that a client can be seen to run.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use gmc_stage::{Game, Stage};

/// The programs the made-up game has.
const PROGRAMS: [&str; 3] = ["Run.exe", "Gersang.exe", "AutopatchUpdater.exe"];

fn main() -> ExitCode {
    let own = std::env::current_exe().unwrap_or_default();
    let name = own.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    if PROGRAMS.iter().any(|program| program.eq_ignore_ascii_case(name)) {
        println!("{name} stands in for the game. Close this window to end it.");
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }

    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let [folder, port] = &arguments[..] else {
        eprintln!("usage: gmc-stage <folder> <port>");
        return ExitCode::FAILURE;
    };
    let Ok(port) = port.parse() else {
        eprintln!("{port} is no port");
        return ExitCode::FAILURE;
    };
    match serve(Path::new(folder), port, &own) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn serve(folder: &Path, port: u16, own: &Path) -> std::io::Result<()> {
    let mut game = Game::new();
    let program = std::fs::read(own)?;
    // A program that has bytes behind its end still runs, so each version has other ones.
    let stand_in = |path: &str, version: u32| {
        PROGRAMS.contains(&path).then(|| [&program[..], format!("{path} {version}").as_bytes()].concat())
    };
    for (path, bytes) in &mut game.install {
        if let Some(program) = stand_in(path, game.installed) {
            *bytes = program;
        }
    }
    for (version, files) in &mut game.patches {
        for (path, bytes) in files {
            if let Some(program) = stand_in(path, *version) {
                *bytes = program;
            }
        }
    }

    let main: PathBuf = folder.join("Gersang");
    if main.exists() {
        println!("{} is there already and is left as it is", main.display());
    } else {
        game.write(game.installed, &main)?;
        println!("{} is a made-up game of version {}", main.display(), game.installed);
    }
    let stage = Stage::empty(port)?;
    stage.publish(&game);
    println!("{} has version {}. Ctrl+C ends it.", stage.address(), game.latest());
    loop {
        std::thread::sleep(Duration::from_secs(5));
        for asked in stage.take_asked() {
            println!("{} {} {}", asked.status, asked.path, asked.range.unwrap_or_default());
        }
    }
}
