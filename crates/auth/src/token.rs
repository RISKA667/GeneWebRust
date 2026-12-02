//! Jetons de session : 256 bits aléatoires, transmis au navigateur dans un
//! cookie. Seule leur empreinte SHA-256 est stockée côté serveur : une fuite
//! du stockage ne permet pas de reprendre une session.

use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};

const TOKEN_BYTES: usize = 32;

/// Génère un nouveau jeton (64 caractères hexadécimaux).
pub fn generate_session_token() -> String {
    let mut bytes = [0u8; TOKEN_BYTES];
    OsRng.fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// Empreinte stockée côté serveur pour un jeton.
pub fn hash_session_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// Rejette d'emblée les valeurs qui ne peuvent pas être un jeton émis par le
/// serveur (évite des accès inutiles au stockage).
pub fn is_well_formed_token(token: &str) -> bool {
    token.len() == TOKEN_BYTES * 2 && token.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jetons_uniques_et_bien_formes() {
        let a = generate_session_token();
        let b = generate_session_token();
        assert_ne!(a, b);
        assert!(is_well_formed_token(&a));
        assert!(is_well_formed_token(&b));
    }

    #[test]
    fn empreinte_deterministe_et_differente_du_jeton() {
        let token = generate_session_token();
        assert_eq!(hash_session_token(&token), hash_session_token(&token));
        assert_ne!(hash_session_token(&token), token);
    }

    #[test]
    fn valeurs_mal_formees() {
        assert!(!is_well_formed_token(""));
        assert!(!is_well_formed_token("abc"));
        assert!(!is_well_formed_token(&"z".repeat(64)));
        assert!(!is_well_formed_token(&"a".repeat(65)));
    }
}
