//! Règles d'accès.
//!
//! | Qui                                   | Lire le public | Lire le privé | Écrire |
//! |---------------------------------------|:--------------:|:-------------:|:------:|
//! | Visiteur anonyme                      | oui            | non           | non    |
//! | Wizard `ReadAll`                      | oui            | oui           | non    |
//! | Wizard `WriteAll` ou `DeleteAll`      | oui            | oui           | oui*   |
//! | Wizard administrateur (`is_admin`)    | oui            | oui           | oui    |
//!
//! \* `DeleteAll` donne la lecture du privé mais pas l'écriture.
//! `WriteOwn` et `DeleteOwn` ne sont pas encore pris en charge : la notion de
//! propriétaire d'une fiche n'existe pas encore dans le modèle, ces
//! permissions n'accordent donc rien de plus que la lecture publique.

use genealogy_types::{Permission, WizardId};

/// Wizard authentifié, tel que chargé depuis la base.
#[derive(Debug, Clone)]
pub struct WizardIdentity {
    pub id: WizardId,
    pub username: String,
    pub is_admin: bool,
    pub permissions: Vec<Permission>,
}

impl WizardIdentity {
    fn has(&self, wanted: fn(&Permission) -> bool) -> bool {
        self.permissions.iter().any(wanted)
    }
}

/// Auteur d'une requête.
#[derive(Debug, Clone, Default)]
pub enum Viewer {
    #[default]
    Anonymous,
    Wizard(WizardIdentity),
}

/// Refus d'accès.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessError {
    /// Aucune session valide.
    Unauthenticated,
    /// Session valide, droits insuffisants.
    Forbidden,
}

impl AccessError {
    /// Code machine exposé aux clients (extension GraphQL `code`).
    pub fn code(self) -> &'static str {
        match self {
            AccessError::Unauthenticated => "UNAUTHENTICATED",
            AccessError::Forbidden => "FORBIDDEN",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            AccessError::Unauthenticated => "Authentification requise",
            AccessError::Forbidden => "Permission insuffisante",
        }
    }
}

impl Viewer {
    pub fn identity(&self) -> Option<&WizardIdentity> {
        match self {
            Viewer::Anonymous => None,
            Viewer::Wizard(identity) => Some(identity),
        }
    }

    pub fn wizard_id(&self) -> Option<WizardId> {
        self.identity().map(|w| w.id)
    }

    /// Peut lire les fiches privées.
    pub fn can_read_private(&self) -> bool {
        self.identity().is_some_and(|w| {
            w.is_admin
                || w.has(|p| {
                    matches!(
                        p,
                        Permission::ReadAll | Permission::WriteAll | Permission::DeleteAll
                    )
                })
        })
    }

    /// Peut créer et modifier des fiches.
    pub fn can_write(&self) -> bool {
        self.identity()
            .is_some_and(|w| w.is_admin || w.has(|p| matches!(p, Permission::WriteAll)))
    }

    /// Une fiche de ce niveau de confidentialité est-elle visible ?
    pub fn can_see(&self, public: bool) -> bool {
        public || self.can_read_private()
    }

    /// Exige un wizard autorisé à écrire et renvoie son identifiant, qui
    /// devient l'auteur de la modification.
    pub fn require_writer(&self) -> Result<WizardId, AccessError> {
        match self {
            Viewer::Anonymous => Err(AccessError::Unauthenticated),
            Viewer::Wizard(w) if self.can_write() => Ok(w.id),
            Viewer::Wizard(_) => Err(AccessError::Forbidden),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn wizard(is_admin: bool, permissions: Vec<Permission>) -> Viewer {
        Viewer::Wizard(WizardIdentity {
            id: WizardId(Uuid::new_v4()),
            username: "test".into(),
            is_admin,
            permissions,
        })
    }

    #[test]
    fn anonyme() {
        let v = Viewer::Anonymous;
        assert!(v.can_see(true));
        assert!(!v.can_see(false));
        assert!(!v.can_write());
        assert_eq!(v.require_writer(), Err(AccessError::Unauthenticated));
    }

    #[test]
    fn wizard_sans_permission() {
        let v = wizard(false, vec![]);
        assert!(!v.can_see(false));
        assert_eq!(v.require_writer(), Err(AccessError::Forbidden));
    }

    #[test]
    fn lecture_seule() {
        let v = wizard(false, vec![Permission::ReadAll]);
        assert!(v.can_see(false));
        assert_eq!(v.require_writer(), Err(AccessError::Forbidden));
    }

    #[test]
    fn redacteur() {
        let v = wizard(false, vec![Permission::WriteAll]);
        assert!(v.can_see(false));
        assert_eq!(v.require_writer(), Ok(v.wizard_id().unwrap()));
    }

    #[test]
    fn administrateur() {
        let v = wizard(true, vec![]);
        assert!(v.can_see(false));
        assert!(v.require_writer().is_ok());
    }

    #[test]
    fn permissions_non_prises_en_charge_n_accordent_rien() {
        let v = wizard(false, vec![Permission::WriteOwn, Permission::DeleteOwn]);
        assert!(!v.can_see(false));
        assert_eq!(v.require_writer(), Err(AccessError::Forbidden));
    }

    #[test]
    fn suppression_globale_lit_mais_n_ecrit_pas() {
        let v = wizard(false, vec![Permission::DeleteAll]);
        assert!(v.can_see(false));
        assert_eq!(v.require_writer(), Err(AccessError::Forbidden));
    }
}
