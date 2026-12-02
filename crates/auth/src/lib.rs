//! Briques d'authentification et d'autorisation, sans entrée/sortie :
//! hachage des mots de passe, jetons de session et règles d'accès.
//!
//! Le stockage (PostgreSQL pour les wizards, Redis pour les sessions) vit
//! dans la crate `database` ; le branchement HTTP dans `server`.

pub mod password;
pub mod policy;
pub mod token;

pub use policy::{AccessError, Viewer, WizardIdentity};
