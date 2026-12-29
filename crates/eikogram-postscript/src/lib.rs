//! The eikogram PostScript crate: the published face of the eikogram-postscript
//! engine, re-exporting the PostScript lexer, the token stream, the
//! Document Structuring Conventions (DSC) parser, and the serializer.
//!
//! On top of the core token stream this crate adds the typed PostScript page
//! model ([`model`]) and its Eikogram Drawing Model projection
//! ([`eikogram`], which implements `eikogram::ToDrawing` and
//! `eikogram::FromDrawing` for [`Document`]).

pub mod eikogram;
pub mod model;

pub use eikogram_postscript_core::*;

pub use crate::eikogram::{
    document_to_drawing, document_to_postscript, drawing_to_document, drawing_to_postscript,
    page_to_drawing, postscript_bytes_to_drawing, postscript_to_drawing, LoweredDocument,
    ProjectedDrawing,
};
pub use crate::model::{Document, Op, Page, ParseError};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_postscript_program_tokenizes() {
        let tokens = tokenize("%!PS-Adobe-3.0\n100 200 moveto\n").expect("the program tokenizes");
        assert!(!tokens.is_empty());
    }
}
