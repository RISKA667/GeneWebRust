//! Événements datés (naissance, mariage, décès), avec lieu et sources.

use std::collections::HashMap;

use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use genealogy_types::dates::GenealogicalDate;
use genealogy_types::{FamilyId, PersonId, WizardId};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

/// Événements principaux d'une fiche.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EventKind {
    Birth,
    Death,
    Marriage,
}

impl EventKind {
    /// Valeur de la colonne `event_type` (nom de `genealogy_types::EventType`).
    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::Birth => "Birth",
            EventKind::Death => "Death",
            EventKind::Marriage => "Marriage",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "Birth" => EventKind::Birth,
            "Death" => EventKind::Death,
            "Marriage" => EventKind::Marriage,
            _ => return None,
        })
    }

    /// Naissance et décès concernent une personne, le mariage une famille.
    pub fn is_personal(self) -> bool {
        !matches!(self, EventKind::Marriage)
    }
}

/// À qui appartient un événement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventOwner {
    Person(PersonId),
    Family(FamilyId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRecord {
    pub id: Uuid,
    pub title: String,
    pub author: Option<String>,
    pub publication_info: Option<String>,
    pub repository: Option<String>,
    pub notes: Option<String>,
}

/// Source à enregistrer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SourceDraft {
    pub title: String,
    pub author: Option<String>,
    pub publication_info: Option<String>,
    pub repository: Option<String>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone)]
pub struct EventRecord {
    pub id: Uuid,
    pub owner: EventOwner,
    pub kind: EventKind,
    pub date: Option<GenealogicalDate>,
    pub place: Option<String>,
    pub notes: Option<String>,
    pub sources: Vec<SourceRecord>,
}

/// Contenu d'un événement à enregistrer (remplace l'existant).
#[derive(Debug, Clone, Default)]
pub struct EventDraft {
    pub date: Option<GenealogicalDate>,
    pub place: Option<String>,
    pub notes: Option<String>,
    pub sources: Vec<SourceDraft>,
}

pub struct EventRepository {
    postgres: PgPool,
}

const EVENT_COLUMNS: &str = "e.id, e.person_id, e.family_id, e.event_type, e.date_type, \
     e.date_value, e.date_granularity, e.date_value_end, e.date_end_granularity, \
     p.name AS place, e.notes";

impl EventRepository {
    pub fn new(postgres: PgPool) -> Self {
        Self { postgres }
    }

    /// Événements des personnes demandées (une requête pour toutes, plus
    /// une pour leurs sources).
    pub async fn for_persons(&self, ids: &[PersonId], kinds: &[EventKind]) -> Result<Vec<EventRecord>> {
        let uuids: Vec<Uuid> = ids.iter().map(|id| id.0).collect();
        self.load("e.person_id = ANY($1)", &uuids, kinds).await
    }

    /// Événements des familles demandées.
    pub async fn for_families(&self, ids: &[FamilyId], kinds: &[EventKind]) -> Result<Vec<EventRecord>> {
        let uuids: Vec<Uuid> = ids.iter().map(|id| id.0).collect();
        self.load("e.family_id = ANY($1)", &uuids, kinds).await
    }

    async fn load(&self, owner_filter: &str, ids: &[Uuid], kinds: &[EventKind]) -> Result<Vec<EventRecord>> {
        if ids.is_empty() || kinds.is_empty() {
            return Ok(Vec::new());
        }
        let kind_names: Vec<&str> = kinds.iter().map(|k| k.as_str()).collect();
        let rows = sqlx::query(&format!(
            "SELECT {EVENT_COLUMNS}
             FROM events e LEFT JOIN places p ON p.id = e.place_id
             WHERE {owner_filter} AND e.event_type = ANY($2)"
        ))
        .bind(ids)
        .bind(&kind_names)
        .fetch_all(&self.postgres)
        .await?;

        let mut events: Vec<EventRecord> = rows.iter().filter_map(row_to_event).collect();
        let event_ids: Vec<Uuid> = events.iter().map(|e| e.id).collect();
        let mut sources = self.sources_for(&event_ids).await?;
        for event in &mut events {
            event.sources = sources.remove(&event.id).unwrap_or_default();
        }
        Ok(events)
    }

    async fn sources_for(&self, event_ids: &[Uuid]) -> Result<HashMap<Uuid, Vec<SourceRecord>>> {
        let mut map: HashMap<Uuid, Vec<SourceRecord>> = HashMap::new();
        if event_ids.is_empty() {
            return Ok(map);
        }
        let rows = sqlx::query(
            r#"
            SELECT es.event_id, s.id, s.title, s.author, s.publication_info, s.repository, s.notes
            FROM event_sources es JOIN sources s ON s.id = es.source_id
            WHERE es.event_id = ANY($1)
            ORDER BY es.event_id, es.position
            "#,
        )
        .bind(event_ids)
        .fetch_all(&self.postgres)
        .await?;
        for row in rows {
            map.entry(row.get("event_id")).or_default().push(SourceRecord {
                id: row.get("id"),
                title: row.get("title"),
                author: row.get("author"),
                publication_info: row.get("publication_info"),
                repository: row.get("repository"),
                notes: row.get("notes"),
            });
        }
        Ok(map)
    }

    /// Crée ou remplace l'événement `kind` de `owner`, en une transaction :
    /// lieu (partagé, retrouvé sans tenir compte de la casse), date, notes et
    /// sources (celles de l'ancien événement sont supprimées).
    pub async fn set(
        &self,
        owner: EventOwner,
        kind: EventKind,
        draft: &EventDraft,
        updated_by: WizardId,
    ) -> Result<EventRecord> {
        check_owner(owner, kind)?;
        let mut tx = self.postgres.begin().await?;

        let place_id = match draft.place.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(name) => Some(upsert_place(&mut tx, name).await?),
            None => None,
        };

        let stored = draft.date.map(|d| d.to_storage());
        let (owner_column, owner_id, conflict) = match owner {
            EventOwner::Person(id) => (
                "person_id",
                id.0,
                "(person_id, event_type) WHERE person_id IS NOT NULL AND event_type IN ('Birth', 'Death')",
            ),
            EventOwner::Family(id) => (
                "family_id",
                id.0,
                "(family_id, event_type) WHERE family_id IS NOT NULL AND event_type = 'Marriage'",
            ),
        };
        // Insertion ou mise à jour atomique grâce aux index uniques partiels.
        let event_id: Uuid = sqlx::query_scalar(&format!(
            "INSERT INTO events (id, {owner_column}, event_type, date_type, date_value,
                                 date_granularity, date_value_end, date_end_granularity,
                                 place_id, notes, updated_by, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, NOW())
             ON CONFLICT {conflict} DO UPDATE SET
                 date_type = EXCLUDED.date_type,
                 date_value = EXCLUDED.date_value,
                 date_granularity = EXCLUDED.date_granularity,
                 date_value_end = EXCLUDED.date_value_end,
                 date_end_granularity = EXCLUDED.date_end_granularity,
                 place_id = EXCLUDED.place_id,
                 notes = EXCLUDED.notes,
                 updated_by = EXCLUDED.updated_by,
                 updated_at = NOW()
             RETURNING id"
        ))
        .bind(Uuid::new_v4())
        .bind(owner_id)
        .bind(kind.as_str())
        .bind(stored.as_ref().map_or("unknown", |s| s.qualifier))
        .bind(stored.as_ref().map(|s| s.start))
        .bind(stored.as_ref().map(|s| s.granularity))
        .bind(stored.as_ref().and_then(|s| s.end))
        .bind(stored.as_ref().and_then(|s| s.end_granularity))
        .bind(place_id)
        .bind(draft.notes.as_deref().map(str::trim).filter(|n| !n.is_empty()))
        .bind(updated_by.0)
        .fetch_one(&mut *tx)
        .await?;

        // Les sources sont propres à l'événement : on remplace l'ensemble.
        delete_event_sources(&mut tx, event_id).await?;
        for (position, source) in draft.sources.iter().enumerate() {
            let source_id = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO sources (id, title, author, publication_info, repository, notes)
                 VALUES ($1, $2, $3, $4, $5, $6)",
            )
            .bind(source_id)
            .bind(source.title.trim())
            .bind(clean(&source.author))
            .bind(clean(&source.publication_info))
            .bind(clean(&source.repository))
            .bind(clean(&source.notes))
            .execute(&mut *tx)
            .await?;
            sqlx::query("INSERT INTO event_sources (event_id, source_id, position) VALUES ($1, $2, $3)")
                .bind(event_id)
                .bind(source_id)
                .bind(position as i32)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;

        let reloaded = match owner {
            EventOwner::Person(id) => self.for_persons(&[id], &[kind]).await?,
            EventOwner::Family(id) => self.for_families(&[id], &[kind]).await?,
        };
        reloaded
            .into_iter()
            .next()
            .ok_or_else(|| anyhow!("événement introuvable après enregistrement"))
    }

    /// Supprime l'événement `kind` de `owner` et ses sources. Renvoie `false`
    /// s'il n'existait pas.
    pub async fn clear(&self, owner: EventOwner, kind: EventKind) -> Result<bool> {
        check_owner(owner, kind)?;
        let (column, id) = match owner {
            EventOwner::Person(id) => ("person_id", id.0),
            EventOwner::Family(id) => ("family_id", id.0),
        };
        let mut tx = self.postgres.begin().await?;
        let event_id: Option<Uuid> = sqlx::query_scalar(&format!(
            "SELECT id FROM events WHERE {column} = $1 AND event_type = $2 FOR UPDATE"
        ))
        .bind(id)
        .bind(kind.as_str())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(event_id) = event_id else {
            return Ok(false);
        };
        delete_event_sources(&mut tx, event_id).await?;
        sqlx::query("DELETE FROM events WHERE id = $1")
            .bind(event_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }
}

fn check_owner(owner: EventOwner, kind: EventKind) -> Result<()> {
    match (owner, kind.is_personal()) {
        (EventOwner::Person(_), true) | (EventOwner::Family(_), false) => Ok(()),
        _ => Err(anyhow!(
            "l'événement {} ne s'applique pas à ce type de fiche",
            kind.as_str()
        )),
    }
}

fn clean(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

async fn upsert_place(tx: &mut Transaction<'_, Postgres>, name: &str) -> Result<Uuid> {
    // `DO UPDATE` (sans effet) plutôt que `DO NOTHING` pour que `RETURNING`
    // renvoie aussi l'identifiant d'un lieu déjà connu.
    Ok(sqlx::query_scalar(
        "INSERT INTO places (id, name) VALUES ($1, $2)
         ON CONFLICT ((lower(name))) DO UPDATE SET name = places.name
         RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(name)
    .fetch_one(&mut **tx)
    .await?)
}

async fn delete_event_sources(tx: &mut Transaction<'_, Postgres>, event_id: Uuid) -> Result<()> {
    sqlx::query(
        "DELETE FROM sources WHERE id IN (SELECT source_id FROM event_sources WHERE event_id = $1)",
    )
    .bind(event_id)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn row_to_event(row: &sqlx::postgres::PgRow) -> Option<EventRecord> {
    let kind = EventKind::parse(row.get::<String, _>("event_type").as_str())?;
    let owner = match (
        row.get::<Option<Uuid>, _>("person_id"),
        row.get::<Option<Uuid>, _>("family_id"),
    ) {
        (Some(p), None) => EventOwner::Person(PersonId(p)),
        (None, Some(f)) => EventOwner::Family(FamilyId(f)),
        _ => return None,
    };
    let date = row.get::<Option<NaiveDate>, _>("date_value").and_then(|start| {
        let granularity: Option<String> = row.get("date_granularity");
        let end_granularity: Option<String> = row.get("date_end_granularity");
        GenealogicalDate::from_storage(
            row.get::<String, _>("date_type").as_str(),
            start,
            granularity.as_deref().unwrap_or("day"),
            row.get("date_value_end"),
            end_granularity.as_deref(),
        )
    });
    Some(EventRecord {
        id: row.get("id"),
        owner,
        kind,
        date,
        place: row.get("place"),
        notes: row.get("notes"),
        sources: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_d_evenement() {
        for kind in [EventKind::Birth, EventKind::Death, EventKind::Marriage] {
            assert_eq!(EventKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(EventKind::parse("Baptism"), None);
    }

    #[test]
    fn proprietaire_coherent() {
        let person = EventOwner::Person(PersonId(Uuid::new_v4()));
        let family = EventOwner::Family(FamilyId(Uuid::new_v4()));
        assert!(check_owner(person, EventKind::Birth).is_ok());
        assert!(check_owner(person, EventKind::Death).is_ok());
        assert!(check_owner(family, EventKind::Marriage).is_ok());
        assert!(check_owner(person, EventKind::Marriage).is_err());
        assert!(check_owner(family, EventKind::Birth).is_err());
    }

    #[test]
    fn champs_vides_ignores() {
        assert_eq!(clean(&Some("  ".into())), None);
        assert_eq!(clean(&Some(" AD69 ".into())), Some("AD69"));
        assert_eq!(clean(&None), None);
    }
}
