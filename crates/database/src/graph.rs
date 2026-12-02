//! Graphe de parenté, parcouru par requêtes récursives PostgreSQL sur la
//! vue `parent_links` (migration 004).
//!
//! Les requêtes dédoublonnent les lignes à chaque itération (`UNION`, pas
//! `UNION ALL`) : un ancêtre atteint par plusieurs chemins (implexe) n'est
//! traité qu'une fois par profondeur, et un cycle dans des données erronées
//! ne fait pas boucler la requête.

use std::collections::HashMap;

use anyhow::Result;
use genealogy_types::PersonId;
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// Profondeur maximale explorée pour les ascendants affichés.
pub const MAX_ANCESTOR_DEPTH: u32 = 64;

/// Père et mère connus d'un individu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParentPair {
    pub father: Option<PersonId>,
    pub mother: Option<PersonId>,
}

pub struct GraphRepository {
    postgres: PgPool,
}

impl GraphRepository {
    pub fn new(postgres: PgPool) -> Self {
        Self { postgres }
    }

    /// Ascendants de `person` jusqu'à `generations` générations, chacun avec
    /// sa plus petite distance (1 = parent), triés par distance.
    pub async fn ancestors(&self, person: PersonId, generations: u32) -> Result<Vec<(PersonId, u32)>> {
        let generations = generations.min(MAX_ANCESTOR_DEPTH) as i32;
        let rows = sqlx::query(
            r#"
            WITH RECURSIVE anc(id, depth) AS (
                SELECT parent, 1 FROM parent_links WHERE child = $1
                UNION
                SELECT pl.parent, anc.depth + 1
                FROM anc JOIN parent_links pl ON pl.child = anc.id
                WHERE anc.depth < $2
            )
            SELECT id, min(depth) AS depth FROM anc GROUP BY id ORDER BY depth, id
            "#,
        )
        .bind(person.0)
        .bind(generations)
        .fetch_all(&self.postgres)
        .await?;
        Ok(rows
            .iter()
            .map(|r| (PersonId(r.get::<Uuid, _>("id")), r.get::<i32, _>("depth") as u32))
            .collect())
    }

    /// Toute l'ascendance des personnes données (elles comprises), sous forme
    /// de couples de parents, en une requête. Sert au calcul de
    /// consanguinité et des liens de parenté.
    pub async fn ancestry(&self, roots: &[PersonId]) -> Result<HashMap<PersonId, ParentPair>> {
        let roots: Vec<Uuid> = roots.iter().map(|p| p.0).collect();
        let rows = sqlx::query(
            r#"
            WITH RECURSIVE anc(id) AS (
                SELECT unnest($1::uuid[])
                UNION
                SELECT pl.parent FROM anc JOIN parent_links pl ON pl.child = anc.id
            )
            SELECT pl.child, pl.parent, pl.role
            FROM parent_links pl
            WHERE pl.child IN (SELECT id FROM anc)
            "#,
        )
        .bind(&roots)
        .fetch_all(&self.postgres)
        .await?;
        let mut map: HashMap<PersonId, ParentPair> = HashMap::new();
        for row in rows {
            let child = PersonId(row.get::<Uuid, _>("child"));
            let parent = PersonId(row.get::<Uuid, _>("parent"));
            let entry = map.entry(child).or_default();
            if row.get::<String, _>("role") == "father" {
                entry.father = Some(parent);
            } else {
                entry.mother = Some(parent);
            }
        }
        Ok(map)
    }
}
