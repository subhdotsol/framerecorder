//! Prints the private data in a video: `cargo run --release --example find -- video.mp4 emails,keys`
//!
//! The kinds are emails, phones, cards, keys and faces. Everything else is a word to look for.

use std::path::Path;

use editor::find::{Wanted, find};

fn main() -> Result<(), String> {
    let mut arguments = std::env::args().skip(1);
    let video = arguments.next().ok_or("which video?")?;
    let kinds = arguments.next();
    let mut wanted = Wanted::default();
    for kind in kinds
        .as_deref()
        .unwrap_or("emails,phones,cards,keys")
        .split(',')
    {
        match kind {
            "emails" => wanted.emails = true,
            "phones" => wanted.phones = true,
            "cards" => wanted.cards = true,
            "keys" => wanted.keys = true,
            "faces" => wanted.faces = true,
            word => wanted.words.push(word.into()),
        }
    }
    for found in find(Path::new(&video), &wanted, |_| true)?.unwrap_or_default() {
        println!(
            "{:?} from {:.2} s to {:.2} s, {} places, first {:.3?}",
            found.kind,
            found.start,
            found.end,
            found.track.len(),
            found.track[0].area,
        );
    }
    Ok(())
}
