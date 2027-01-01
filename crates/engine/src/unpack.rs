//! Unpacking the blocks of the full install while they come in.
//!
//! A block is one long stream in which its files lie one behind the other. To get at one of
//! them everything before it has to be unpacked as well, and nothing behind it.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use gmc_game::{Block, GamePath, Install, Packed, Server, ServerError, Stop};
use lzma_rust2::{Action, Lzma2Stream, Status};

use crate::fetch::{finish, part_of, time_of};
use crate::hands::{Hands, NewFile};
use crate::meter::Meter;

/// How much is unpacked before it is handed on.
const PORTION: usize = 1 << 20;

/// How often a block is fetched whose files turn out to be damaged. It comes over a line that
/// notices damage, so what is wrong is most likely wrong on the server.
const ATTEMPTS: u32 = 3;

/// What comes out of a block. The numbers are the places in [`Install::files`].
pub enum Piece<'a> {
    /// The next bytes of a file.
    Bytes(usize, &'a [u8]),
    /// There are no more of them. Says whether they were what the list says.
    End(usize, bool),
}

/// Why a block is not unpacked any further.
#[derive(Debug)]
pub enum Stuck<E> {
    /// What came in is not what the list says is in the block.
    Damaged,
    /// Whoever takes the pieces has failed.
    Taker(E),
}

/// A block that is being unpacked.
pub struct Unpacking<'a> {
    stream: Lzma2Stream,
    files: &'a [Packed],
    /// The file whose bytes come next, and the one behind the last of the block.
    at: usize,
    end: usize,
    /// How much of it there was so far.
    had: u64,
    hasher: crc32fast::Hasher,
    buffer: Vec<u8>,
}

impl<'a> Unpacking<'a> {
    pub fn new(install: &'a Install, block: &Block) -> Unpacking<'a> {
        Unpacking {
            stream: Lzma2Stream::new(block.dictionary),
            files: &install.files,
            at: block.files.start,
            end: block.files.end,
            had: 0,
            hasher: crc32fast::Hasher::new(),
            buffer: vec![0; PORTION],
        }
    }

    /// Takes in the next bytes of the block, and hands on everything they unpack to.
    pub fn feed<E>(&mut self, mut packed: &[u8], give: &mut dyn FnMut(Piece) -> Result<(), E>) -> Result<(), Stuck<E>> {
        let mut buffer = std::mem::take(&mut self.buffer);
        let outcome = loop {
            let Ok(step) = self.stream.process(packed, &mut buffer, Action::Run) else { break Err(Stuck::Damaged) };
            packed = &packed[step.bytes_consumed..];
            if let Err(stuck) = self.hand_out(&buffer[..step.bytes_produced], give) {
                break Err(stuck);
            }
            if step.status == Status::StreamEnd || (step.bytes_consumed, step.bytes_produced) == (0, 0) {
                break Ok(());
            }
        };
        self.buffer = buffer;
        outcome
    }

    fn hand_out<E>(&mut self, mut bytes: &[u8], give: &mut dyn FnMut(Piece) -> Result<(), E>) -> Result<(), Stuck<E>> {
        while !bytes.is_empty() {
            // More than the list says.
            let Some(file) = self.files.get(self.at).filter(|_| self.at < self.end) else { return Err(Stuck::Damaged) };
            let len = (file.size - self.had).min(bytes.len() as u64);
            let (part, rest) = bytes.split_at(len as usize);
            bytes = rest;
            self.hasher.update(part);
            self.had += len;
            give(Piece::Bytes(self.at, part)).map_err(Stuck::Taker)?;
            if self.had == file.size {
                let is_right = std::mem::take(&mut self.hasher).finalize() == file.crc;
                give(Piece::End(self.at, is_right)).map_err(Stuck::Taker)?;
                (self.at, self.had) = (self.at + 1, 0);
            }
        }
        Ok(())
    }

    /// Whether every file of the block has come out of it.
    pub fn is_done(&self) -> bool {
        self.at == self.end
    }

    /// The file it is at.
    pub fn at(&self) -> usize {
        self.at.min(self.end.saturating_sub(1))
    }
}

/// Why files could not be taken out of a block.
#[derive(Debug)]
pub enum Failure {
    /// The file with this place in the list could not be written.
    Disk(usize, io::Error),
    /// It came damaged each time.
    Damaged(GamePath),
    Server(ServerError),
}

/// Makes a file without contents, as whole as any other.
pub fn write_empty(to: &Path, hands: &Hands) -> io::Result<()> {
    hands.remove_file(&part_of(to))?;
    finish(hands.create(&part_of(to))?, to, hands)
}

/// Why the bytes of a block are not taken in any more.
enum End {
    Enough,
    Damaged(usize),
    Disk(usize, io::Error),
}

/// Where files are taken from.
pub struct Pack<'a> {
    pub server: &'a Server,
    pub install: &'a Install,
    pub block: &'a Block,
}

/// Fetches as much of a block as it takes to get the files that are `wanted`, by their places
/// in the list, and lays each of them where it is said to go. `got` is told of each one that
/// lies there.
pub fn take_from_block(
    pack: &Pack,
    wanted: &mut BTreeMap<usize, PathBuf>,
    hands: &Hands,
    stop: Stop,
    meter: &Meter,
    got: &mut dyn FnMut(usize),
) -> Result<(), Failure> {
    let Pack { server, install, block } = *pack;
    let mut attempts = 0;
    while !wanted.is_empty() {
        let mut unpacking = Unpacking::new(install, block);
        let mut file: Option<NewFile> = None;
        let mut ended = None;
        let mut take = |piece: Piece| -> Result<(), End> {
            let (Piece::Bytes(at, _) | Piece::End(at, _)) = piece;
            let Some(to) = wanted.get(&at) else { return Ok(()) };
            let mut write = || {
                if file.is_none() {
                    hands.remove_file(&part_of(to))?;
                    file = Some(hands.create(&part_of(to))?);
                }
                match (&piece, &mut file) {
                    (Piece::Bytes(_, bytes), Some(file)) => file.write(bytes)?,
                    (Piece::End(_, true), Some(_)) => {
                        let file = file.take().expect("it is there");
                        file.date(install.files[at].modified.and_then(time_of));
                        finish(file, to, hands)?;
                    }
                    _ => {}
                }
                Ok(())
            };
            write().map_err(|e| End::Disk(at, e))?;
            if let Piece::End(_, is_right) = piece {
                if !is_right {
                    return Err(End::Damaged(at));
                }
                wanted.remove(&at);
                got(at);
                if wanted.is_empty() {
                    return Err(End::Enough);
                }
            }
            Ok(())
        };
        let read = server.reader(&install.file).read(block.at, block.at + block.packed, stop, &mut |bytes| {
            meter.add(bytes.len() as u64, 0);
            unpacking.feed(bytes, &mut take).map_err(|stuck| {
                ended = Some(match stuck {
                    Stuck::Damaged => End::Damaged(unpacking.at()),
                    Stuck::Taker(end) => end,
                });
                // Only to have it read no further.
                ServerError::Stopped
            })
        });
        // What was written of a file that did not get whole is of no use.
        if let Some(file) = file {
            let part = file.path().to_path_buf();
            drop(file);
            let _ = hands.remove_file(&part);
        }
        let damaged = match (ended, read) {
            (Some(End::Enough), _) => return Ok(()),
            (Some(End::Disk(at, e)), _) => return Err(Failure::Disk(at, e)),
            (Some(End::Damaged(at)), _) => at,
            (None, Err(e)) => return Err(Failure::Server(e)),
            // All of it came in, and it held less than the list says.
            (None, Ok(())) => unpacking.at(),
        };
        attempts += 1;
        if attempts == ATTEMPTS {
            let first = wanted.keys().next().copied().unwrap_or(damaged);
            return Err(Failure::Damaged(install.files[first].path.clone()));
        }
    }
    Ok(())
}
