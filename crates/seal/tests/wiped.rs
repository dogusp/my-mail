//! What stays of a private key in the memory of my-mail itself, after it was read from a file.
//!
//! **One test alone**, in a program of its own: it searches all the memory there is.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used)]

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use my_mail_seal::own::KeyFile;
use zeroize::{Zeroize, Zeroizing};

/// What is searched for is only ever in memory with this over it, or the search would find itself.
const HIDE: u8 = 0x5a;
/// How much is read at a time.
const PIECE: usize = 1 << 20;
/// How much of it is searched for at each place.
const LONG: usize = 40;
/// How long a part of the key is, and in how many places it is looked for.
const LENGTH: usize = 30_000;
const PLACES: usize = 10;

/// What the search needs, made once: memory it asked for later could be what it is to find something in.
struct Search {
    maps: String,
    piece: Zeroizing<Vec<u8>>,
}

impl Search {
    fn new() -> Self {
        Self {
            maps: String::with_capacity(PIECE),
            piece: Zeroizing::new(vec![0; PIECE + LONG]),
        }
    }

    /// How often any of these lies in this process's memory.
    fn times(&mut self, all_hidden: &[Vec<u8>]) -> usize {
        self.maps.clear();
        let mut maps = File::open("/proc/self/maps").unwrap();
        maps.read_to_string(&mut self.maps).unwrap();
        times(&self.maps, &mut self.piece, all_hidden)
    }
}

fn times(maps: &str, piece: &mut [u8], all_hidden: &[Vec<u8>]) -> usize {
    let mut memory = File::open("/proc/self/mem").unwrap();
    let own = piece.as_ptr().addr()..piece.as_ptr().addr() + piece.len();
    let mut found = 0;
    for line in maps.lines() {
        let mut words = line.split(' ');
        let (from, to) = words.next().unwrap().split_once('-').unwrap();
        let number = |text| usize::from_str_radix(text, 16).unwrap();
        let (from, to) = (number(from), number(to));
        if !words.next().unwrap().starts_with("rw") {
            continue;
        }
        for at in (from..to).step_by(PIECE) {
            // A little of the next piece too, for what lies across the edge.
            let length = (to - at).min(piece.len());
            memory.seek(SeekFrom::Start(at as u64)).unwrap();
            // Some of what the system maps cannot be read so.
            if memory.read_exact(&mut piece[..length]).is_ok() {
                let is_one =
                    |one: &[u8], hidden: &[u8]| one.iter().zip(hidden).all(|(a, b)| a ^ HIDE == *b);
                let is_it = |one: &[u8]| all_hidden.iter().any(|hidden| is_one(one, hidden));
                let windows = piece[..length].windows(LONG).enumerate();
                // Not in what this reads into, and what begins in the next piece is counted there.
                let counts = |place| place < PIECE && !own.contains(&(at + place));
                let all = windows.filter(|(place, one)| counts(*place) && is_it(one));
                found += all.count();
            }
            piece.zeroize();
        }
    }
    found
}

/// Pieces from all over something, hidden. What lay at one place alone may have been written over by chance.
fn hide(whole: &[u8]) -> Vec<Vec<u8>> {
    let pieces = whole.chunks_exact(whole.len() / PLACES);
    let hide = |piece: &[u8]| piece[40..40 + LONG].iter().map(|one| one ^ HIDE).collect();
    pieces.take(PLACES).map(hide).collect()
}

/// A private key of two parts with bytes that are no others', and some of them, hidden.
fn key() -> (Zeroizing<Vec<u8>>, Vec<Vec<u8>>) {
    // Any numbers that do not repeat.
    let mut state = 7_u32;
    let mut key = Zeroizing::new(Vec::with_capacity(2 * LENGTH + 100));
    let length = u32::try_from(LENGTH + 6).unwrap().to_be_bytes();
    for tag in [0xc5, 0xc7] {
        key.extend([&[tag, 0xff][..], &length, &[4, 0, 0, 0, 0, 27]].concat());
        for _ in 0..LENGTH {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            key.push((state >> 16).to_le_bytes()[0]);
        }
    }
    let hidden = hide(&key);
    (key, hidden)
}

/// The key as text, in lines as every program writes them.
fn text(key: &[u8]) -> (Zeroizing<Vec<u8>>, Vec<Vec<u8>>) {
    let whole = Zeroizing::new(STANDARD.encode(key));
    let mut text = Zeroizing::new(Vec::with_capacity(2 * whole.len()));
    text.extend(b"-----BEGIN PGP PRIVATE KEY BLOCK-----\n\n");
    for line in whole.as_bytes().chunks(64) {
        text.extend(line);
        text.push(b'\n');
    }
    text.extend(b"-----END PGP PRIVATE KEY BLOCK-----\n");
    // Pieces that a line end stands in are none that could be found.
    let mut hidden = hide(&text);
    hidden.retain(|one| !one.contains(&(b'\n' ^ HIDE)));
    assert!(hidden.len() > PLACES / 3);
    (text, hidden)
}

#[test]
fn nothing_stays_of_a_private_key() {
    let mut search = Search::new();
    let (key, hidden) = key();
    let (text, hidden_text) = text(&key);
    // The two this test holds.
    let before = (search.times(&hidden), search.times(&hidden_text));
    assert_eq!(before, (PLACES, hidden_text.len()));
    for file in [&key[..], &text] {
        let KeyFile::Pgp(keys) = KeyFile::read(file).unwrap() else {
            unreachable!()
        };
        assert_eq!(search.times(&hidden), 2 * PLACES);
        let written = keys[0].to_text();
        assert_eq!(written[..], text[..]);
        drop((keys, written));
        assert_eq!((search.times(&hidden), search.times(&hidden_text)), before);
    }
    // One that is refused at its end, after most of it was read.
    let mut bad = Zeroizing::new(Vec::with_capacity(2 * text.len()));
    bad.extend(&text[..]);
    bad.extend(b"more");
    assert!(KeyFile::read(&bad).is_err());
    drop(bad);
    assert_eq!((search.times(&hidden), search.times(&hidden_text)), before);
    drop((key, text));
    assert_eq!((search.times(&hidden), search.times(&hidden_text)), (0, 0));
}
