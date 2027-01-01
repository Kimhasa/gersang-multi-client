//! What was moved in a client's folder, or is about to be.
//!
//! A line is on the disk before the move it speaks of is made. So whatever has been moved is
//! in the journal, and what is in the journal may or may not have been moved: which of the
//! two it is, the folder says.

use std::io;

use gmc_game::{GamePath, Version};

use crate::disk::Id;
use crate::hands::{Hands, NewFile};
use crate::ours::Ours;
use crate::plan::{Plan, Purpose, parse_version, version_text};
use crate::text::{self, Read};

/// What the first line of a journal says: what all the moves are for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Head {
    pub plan: u64,
    pub purpose: Purpose,
    pub root: Id,
    pub start: Option<Version>,
    pub target: Version,
}

impl Head {
    pub fn of(plan: &Plan) -> Head {
        Head { plan: plan.id(), purpose: plan.purpose, root: plan.root, start: plan.start, target: plan.target }
    }
}

/// A file that is put in the place of another, or where there was none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Move {
    pub path: GamePath,
    /// The name it waited under.
    pub name: String,
    /// Whether there was a file before. `None` where nothing says so.
    pub had: Option<bool>,
}

/// What a journal has written down.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Steps {
    pub folders: Vec<GamePath>,
    pub moves: Vec<Move>,
}

pub struct Journal<'a> {
    file: NewFile<'a>,
    text: String,
}

const KIND: &str = "journal";

impl<'a> Journal<'a> {
    /// Begins the journal of `plan`. Nothing may be moved before this has returned.
    pub fn begin(ours: &Ours, plan: &Plan, hands: &'a Hands<'a>) -> io::Result<Journal<'a>> {
        let head = Head::of(plan);
        let line = text::line(&[
            "for",
            &format!("{:016x}", head.plan),
            head.purpose.text(),
            &head.root.to_string(),
            &version_text(head.start),
            &head.target.to_string(),
        ]);
        let mut journal = Journal { file: hands.create(&ours.journal())?, text: text::head(KIND) + &line };
        journal.flush()?;
        Ok(journal)
    }

    pub fn folder(&mut self, path: &GamePath) {
        self.text += &text::line(&["folder", path.as_str()]);
    }

    pub fn note(&mut self, step: &Move) {
        let kind = if step.had == Some(true) { "replace" } else { "add" };
        self.text += &text::line(&[kind, step.path.as_str(), &step.name]);
    }

    /// Writes down what was noted. What it speaks of may be done once this has returned.
    pub fn flush(&mut self) -> io::Result<()> {
        self.file.write(self.text.as_bytes())?;
        self.text.clear();
        self.file.flush()
    }
}

/// Reads the journal of a client.
pub fn read(ours: &Ours) -> Read<(Head, Steps)> {
    text::read_log(&ours.journal(), KIND).and_then(|(lines, _)| {
        let mut lines = lines.iter().map(|line| line.iter().map(String::as_str).collect::<Vec<_>>());
        let head = lines.next()?;
        let ["for", plan, purpose, root, start, target] = head[..] else { return None };
        let head = Head {
            plan: u64::from_str_radix(plan, 16).ok()?,
            purpose: Purpose::parse(purpose)?,
            root: root.parse().ok()?,
            start: parse_version(start)?,
            target: parse_version(target)??,
        };
        let mut steps = Steps::default();
        for line in lines {
            match line[..] {
                ["folder", path] => steps.folders.push(GamePath::new(path).ok()?),
                [kind @ ("replace" | "add"), path, name] => steps.moves.push(Move {
                    path: GamePath::new(path).ok()?,
                    name: name.to_owned(),
                    had: Some(kind == "replace"),
                }),
                _ => return None,
            }
        }
        Some((head, steps))
    })
}
