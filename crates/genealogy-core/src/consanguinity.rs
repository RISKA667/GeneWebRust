use std::collections::HashMap;

use anyhow::{anyhow, Result};
use database::{DatabasePool, GraphRepository, ParentPair};
use genealogy_types::PersonId;

use crate::kinship::Pedigree;

/// Budget du calcul en direct (algorithme de Meuwissen et Luo) : nombre
/// d'opérations élémentaires, quelques secondes au plus. Au-delà, le calcul
/// est refusé plutôt que de monopoliser le serveur.
pub const MAX_OPS: u64 = 400_000_000;

/// Identifiant fictif de l'enfant d'un couple, pour calculer le
/// coefficient de parenté de deux personnes (= consanguinité de leur enfant).
const VIRTUAL_CHILD: PersonId = PersonId(uuid::Uuid::from_u128(u128::MAX));

/// Coefficient de parenté de `a` et `b` sur l'ascendance chargée.
pub fn kinship_of(
    ancestry: &HashMap<PersonId, ParentPair>,
    a: PersonId,
    b: PersonId,
    max_ops: u64,
) -> Result<f64, crate::kinship::PedigreeError<PersonId>> {
    let mut pedigree = pedigree_from(ancestry);
    pedigree.add_parent(VIRTUAL_CHILD, a);
    pedigree.add_parent(VIRTUAL_CHILD, b);
    crate::fast_inbreeding::inbreeding(&pedigree, VIRTUAL_CHILD, max_ops)
}

/// Construit le graphe d'ascendance utilisé par les calculs purs.
pub fn pedigree_from(ancestry: &HashMap<PersonId, ParentPair>) -> Pedigree<PersonId> {
    let mut pedigree = Pedigree::new();
    for (child, parents) in ancestry {
        for parent in [parents.father, parents.mother].into_iter().flatten() {
            pedigree.add_parent(*child, parent);
        }
    }
    pedigree
}

/// Calculateur de consanguinité : charge toute l'ascendance depuis
/// PostgreSQL (une requête récursive) puis applique le calcul pur de
/// [`crate::kinship`].
pub struct ConsanguinityCalculator {
    db: DatabasePool,
    cache: HashMap<PersonId, f64>,
}

impl ConsanguinityCalculator {
    pub fn new(db: DatabasePool) -> Self {
        Self {
            db,
            cache: HashMap::new(),
        }
    }

    /// Coefficient de consanguinité de `person_id` (entre 0 et 1).
    pub async fn calculate(&mut self, person_id: PersonId) -> Result<f64> {
        if let Some(value) = self.cache.get(&person_id) {
            return Ok(*value);
        }

        let ancestry = GraphRepository::new(self.db.postgres.clone())
            .ancestry(&[person_id])
            .await?;
        let pedigree = pedigree_from(&ancestry);
        // Calcul CPU potentiellement long : hors des threads de l'exécuteur.
        let coeff = tokio::task::spawn_blocking(move || {
            crate::fast_inbreeding::inbreeding(&pedigree, person_id, MAX_OPS)
        })
            .await?
            .map_err(|err| anyhow!(err.to_string()))?;

        self.cache.insert(person_id, coeff);
        Ok(coeff)
    }

    pub fn cache_len(&self) -> usize {
        self.cache.len()
    }

    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn pid() -> PersonId {
        PersonId(Uuid::new_v4())
    }

    #[test]
    fn graphe_depuis_les_couples_de_parents() {
        let (gp, gm, frere, soeur, enfant) = (pid(), pid(), pid(), pid(), pid());
        let couple = ParentPair {
            father: Some(gp),
            mother: Some(gm),
        };
        let ancestry = HashMap::from([
            (frere, couple),
            (soeur, couple),
            (
                enfant,
                ParentPair {
                    father: Some(frere),
                    mother: Some(soeur),
                },
            ),
        ]);
        let pedigree = pedigree_from(&ancestry);
        assert_eq!(pedigree.inbreeding(enfant).unwrap(), 0.25);
    }

    #[test]
    fn coefficient_de_parente_par_enfant_fictif() {
        let (gp, gm, frere, soeur) = (pid(), pid(), pid(), pid());
        let couple = ParentPair {
            father: Some(gp),
            mother: Some(gm),
        };
        let ancestry = HashMap::from([(frere, couple), (soeur, couple)]);
        assert_eq!(kinship_of(&ancestry, frere, soeur, u64::MAX).unwrap(), 0.25);
        assert_eq!(kinship_of(&ancestry, gp, gm, u64::MAX).unwrap(), 0.0);
        assert_eq!(kinship_of(&ancestry, gp, frere, u64::MAX).unwrap(), 0.25);
    }

    #[test]
    fn parent_inconnu_ignore() {
        let (enfant, mere) = (pid(), pid());
        let ancestry = HashMap::from([(
            enfant,
            ParentPair {
                father: None,
                mother: Some(mere),
            },
        )]);
        assert_eq!(pedigree_from(&ancestry).inbreeding(enfant).unwrap(), 0.0);
    }
}
