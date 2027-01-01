// Copied from kition-sdk crates/kition-fontbook/src/lib.rs by scripts/sync-kit-host.mjs; change it there, not here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::result_large_err)]
#![forbid(unsafe_code)]
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
//! The fonts a Kition engine draws with, in one place for every kit: the faces a kit ships, and
//! the faces its host lends out of the fonts installed where it runs (engine contract E9b). An
//! engine never looks for a font itself (E22).
//!
//! A [`Fontbook`] keeps them for the life of the process and answers which face text in a family
//! is drawn with ([`Fontbook::find`]):
//!
//! 1. a face the host lent whose family has that name, in any language ("宋体" and "SimSun" name
//!    one font);
//! 2. else a face the kit ships under that name.
//!
//! A character no face of the family has is drawn with a face the kit ships
//! ([`Fontbook::shipped_for`]), never with one the host lent: lent faces are there for the text that
//! names them, so what a document looks like never depends on what another document, opened
//! earlier in the same process, asked for.
//!
//! A kit need not have the fonts it ships in memory: it lists the files of its package
//! ([`Fontbook::package`]), the book picks a face as if they were all here, and says which files it
//! needs for that ([`Fontbook::wanted`]; engine contract E9c). A document in English so never loads
//! a Chinese font, and is drawn the same as with every font loaded.
//!
//! The book names faces and says what they hold ([`Face`]). Shaping, line breaking, drawing and
//! writing a font into a file stay with the kit, which reads the face's file ([`Face::data`],
//! [`Face::index`]) with the parser it lays out with.
//!
//! ```
//! use kition_fontbook::Fontbook;
//! use kition_fontbook::testing::TestFont;
//!
//! static BOOK: Fontbook = Fontbook::new();
//!
//! let song = TestFont::new("SimSun").named("宋体").chars("中文").build();
//! assert_eq!(BOOK.lend(vec![(song, vec![])]), 1);
//! let found = BOOK.find("宋体", 700, false).unwrap();
//! assert_eq!(found.face.family(), "SimSun");
//! assert!(found.embolden, "the family has no bold face: its regular one is drawn bolder");
//! assert!(BOOK.shipped_for('中').is_none(), "a lent face draws only text that names it");
//! ```

mod book;
mod emoji;
mod face;
pub mod interim;
pub mod packaged;
mod radicals;
mod tables;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

/// The fonts of kition-resources (<https://github.com/KitionAI/kition-resources>), one description each: a kit
/// lists the ones its package has ([`Fontbook::package`]), and only those are compiled into it.
pub mod kition_fonts {
    use crate::PackagedFont;

    include!("kition_fonts.rs");
}

pub use book::{Family, Fontbook, Found};
pub use emoji::is_emoji;
pub use face::Face;
pub use packaged::{Package, PackagedFont};
pub use radicals::ideograph_of_radical;
