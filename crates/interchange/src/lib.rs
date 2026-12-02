//! Formats d'échange généalogiques, sans accès à la base : lecture d'un
//! fichier vers un [`model::Batch`], écriture d'un lot vers un fichier.
//!
//! - GEDCOM 5.5.1 : lecture ([`gedcom::read_gedcom`]) et écriture
//!   ([`gedcom::write_gedcom`]) ;
//! - GeneWeb `.gw` : lecture ([`gw::read_gw`]).

pub mod encoding;
pub mod gedcom;
pub mod gw;
pub mod model;

pub use model::{Batch, EventRec, FamilyRec, PersonRec, PlaceRec, SourceRec, Warning};
