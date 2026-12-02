//! Hachage des mots de passe avec Argon2id (paramètres par défaut de la crate
//! `argon2`, conformes aux recommandations OWASP).

use std::sync::OnceLock;

use argon2::password_hash::rand_core::OsRng;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;

/// Longueur minimale d'un mot de passe de wizard.
pub const MIN_PASSWORD_LEN: usize = 12;
/// Longueur maximale : évite de faire hacher des entrées démesurées.
pub const MAX_PASSWORD_LEN: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasswordError {
    TooShort,
    TooLong,
    Hashing(String),
}

impl std::fmt::Display for PasswordError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PasswordError::TooShort => write!(
                f,
                "le mot de passe doit contenir au moins {MIN_PASSWORD_LEN} caractères"
            ),
            PasswordError::TooLong => write!(
                f,
                "le mot de passe ne doit pas dépasser {MAX_PASSWORD_LEN} caractères"
            ),
            PasswordError::Hashing(err) => write!(f, "échec du hachage : {err}"),
        }
    }
}

impl std::error::Error for PasswordError {}

/// Vérifie les contraintes de longueur d'un nouveau mot de passe.
pub fn validate_new_password(password: &str) -> Result<(), PasswordError> {
    let len = password.chars().count();
    if len < MIN_PASSWORD_LEN {
        return Err(PasswordError::TooShort);
    }
    if password.len() > MAX_PASSWORD_LEN {
        return Err(PasswordError::TooLong);
    }
    Ok(())
}

/// Hache un nouveau mot de passe (format PHC, sel aléatoire).
pub fn hash_password(password: &str) -> Result<String, PasswordError> {
    validate_new_password(password)?;
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|err| PasswordError::Hashing(err.to_string()))
}

/// Vérifie un mot de passe contre un hachage stocké. Un hachage illisible
/// ou une entrée trop longue renvoient `false`.
pub fn verify_password(password: &str, stored_hash: &str) -> bool {
    if password.len() > MAX_PASSWORD_LEN {
        return false;
    }
    match PasswordHash::new(stored_hash) {
        Ok(parsed) => Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

/// Effectue une vérification factice d'un coût identique à une vraie, pour
/// qu'un identifiant inconnu ne réponde pas plus vite qu'un identifiant
/// existant (ce qui permettrait d'énumérer les comptes).
pub fn dummy_verify(password: &str) {
    static DUMMY_HASH: OnceLock<String> = OnceLock::new();
    let hash = DUMMY_HASH.get_or_init(|| {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(b"mot-de-passe-factice-jamais-utilise", &salt)
            .expect("hachage factice")
            .to_string()
    });
    let _ = verify_password(password, hash);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hachage_puis_verification() {
        let hash = hash_password("correct horse battery staple").unwrap();
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_password("correct horse battery staple", &hash));
        assert!(!verify_password("correct horse battery stapl", &hash));
    }

    #[test]
    fn deux_hachages_du_meme_mot_de_passe_different() {
        let a = hash_password("un mot de passe solide").unwrap();
        let b = hash_password("un mot de passe solide").unwrap();
        assert_ne!(a, b, "le sel doit être aléatoire");
    }

    #[test]
    fn longueurs_refusees() {
        assert_eq!(hash_password("court"), Err(PasswordError::TooShort));
        let long = "x".repeat(MAX_PASSWORD_LEN + 1);
        assert_eq!(hash_password(&long), Err(PasswordError::TooLong));
        assert!(!verify_password(&long, "$argon2id$v=19$m=19456,t=2,p=1$x$y"));
    }

    #[test]
    fn hachage_illisible_refuse_sans_panic() {
        assert!(!verify_password("nimporte quoi du tout", "pas-un-hachage"));
        dummy_verify("nimporte quoi du tout");
    }
}
