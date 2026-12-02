use std::collections::{HashMap, HashSet};

use anyhow::{anyhow, Result};
use database::DatabasePool;
use genealogy_types::PersonId;
use neo4rs::query;
use uuid::Uuid;

use crate::kinship::Pedigree;

/// Nombre maximal de générations chargées pour un calcul. Au-delà, les
/// ancêtres sont considérés comme inconnus (borne de sécurité).
pub const MAX_ANCESTOR_GENERATIONS: usize = 100;

/// Calculateur de consanguinité : charge l'ascendance depuis Neo4j puis
/// applique le calcul pur de [`crate::kinship`].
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

        let pedigree = self.load_pedigree(person_id).await?;
        let coeff = pedigree
            .inbreeding(person_id)
            .map_err(|err| anyhow!(err.to_string()))?;

        self.cache.insert(person_id, coeff);
        Ok(coeff)
    }

    /// Charge l'ascendance par vagues (une requête par génération), en ne
    /// visitant chaque individu qu'une fois : pas d'énumération de chemins,
    /// donc pas d'explosion combinatoire en cas d'implexe.
    async fn load_pedigree(&self, root: PersonId) -> Result<Pedigree<PersonId>> {
        let mut pedigree = Pedigree::new();
        let mut visited: HashSet<PersonId> = HashSet::from([root]);
        let mut frontier = vec![root];

        for _ in 0..MAX_ANCESTOR_GENERATIONS {
            if frontier.is_empty() {
                break;
            }
            let ids: Vec<String> = frontier.iter().map(|p| p.0.to_string()).collect();
            let cypher = query(
                "UNWIND $ids AS cid
                 MATCH (c:Person {id: cid})-[:CHILD_OF]->(p:Person)
                 RETURN c.id AS child, p.id AS parent",
            )
            .param("ids", ids);

            let mut result = self.db.neo4j.execute(cypher).await?;
            let mut next = Vec::new();
            while let Some(row) = result.next().await? {
                let child: String = row.get("child")?;
                let parent: String = row.get("parent")?;
                let child = PersonId(Uuid::parse_str(&child)?);
                let parent = PersonId(Uuid::parse_str(&parent)?);
                pedigree.add_parent(child, parent);
                if visited.insert(parent) {
                    next.push(parent);
                }
            }
            frontier = next;
        }

        Ok(pedigree)
    }

    pub fn cache_len(&self) -> usize {
        self.cache.len()
    }

    pub fn clear_cache(&mut self) {
        self.cache.clear();
    }
}
