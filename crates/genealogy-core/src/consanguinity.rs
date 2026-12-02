use std::collections::HashMap;

use anyhow::{anyhow, Result};
use database::{DatabasePool, GraphRepository, ParentPair};
use genealogy_types::PersonId;

use crate::kinship::Pedigree;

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
        let coeff = tokio::task::spawn_blocking(move || pedigree.inbreeding(person_id))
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
