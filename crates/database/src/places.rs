//! Lieux : entités identifiées, géolocalisées, indexées.
//!
//! Visibilité dans l'index : un événement compte s'il est visible par
//! l'auteur de la requête, c'est-à-dire si l'on peut lire les fiches
//! privées, ou si la personne concernée est publique, ou (pour un mariage)
//! si la famille est publique et au moins un des conjoints aussi. Un lieu
//! n'apparaît aux visiteurs que s'il porte au moins un événement visible.

use anyhow::{anyhow, Result};
use chrono::NaiveDate;
use genealogy_types::dates::GenealogicalDate;
use genealogy_types::{FamilyId, PersonId, WizardId};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::escape_like;
use crate::events::EventKind;

/// Coordonnées WGS 84 en degrés décimaux, toujours valides.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coordinates {
    latitude: f64,
    longitude: f64,
}

impl Coordinates {
    pub fn new(latitude: f64, longitude: f64) -> Result<Self, String> {
        if !latitude.is_finite() || !(-90.0..=90.0).contains(&latitude) {
            return Err(format!("latitude {latitude} hors de [-90, 90]"));
        }
        if !longitude.is_finite() || !(-180.0..=180.0).contains(&longitude) {
            return Err(format!("longitude {longitude} hors de [-180, 180]"));
        }
        Ok(Self { latitude, longitude })
    }

    pub fn latitude(&self) -> f64 {
        self.latitude
    }

    pub fn longitude(&self) -> f64 {
        self.longitude
    }
}

/// Origine des coordonnées d'un lieu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoordinatesSource {
    Manual,
    Nominatim,
}

impl CoordinatesSource {
    pub fn as_str(self) -> &'static str {
        match self {
            CoordinatesSource::Manual => "manual",
            CoordinatesSource::Nominatim => "nominatim",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "manual" => Some(CoordinatesSource::Manual),
            "nominatim" => Some(CoordinatesSource::Nominatim),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlaceRecord {
    pub id: Uuid,
    pub name: String,
    pub locality: Option<String>,
    pub city: Option<String>,
    pub county: Option<String>,
    pub state: Option<String>,
    pub country: Option<String>,
    pub coordinates: Option<Coordinates>,
    pub coordinates_source: Option<CoordinatesSource>,
    pub external_ref: Option<String>,
    pub notes: Option<String>,
}

/// Contenu d'un lieu à enregistrer.
#[derive(Debug, Clone, Default)]
pub struct PlaceDraft {
    pub name: String,
    pub locality: Option<String>,
    pub city: Option<String>,
    pub county: Option<String>,
    pub state: Option<String>,
    pub country: Option<String>,
    pub coordinates: Option<Coordinates>,
    pub coordinates_source: Option<CoordinatesSource>,
    pub external_ref: Option<String>,
    pub notes: Option<String>,
}

/// Nombre d'événements visibles en un lieu.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlaceUsage {
    pub births: i64,
    pub marriages: i64,
    pub deaths: i64,
}

impl PlaceUsage {
    pub fn total(&self) -> i64 {
        self.births + self.marriages + self.deaths
    }
}

#[derive(Debug, Clone)]
pub struct PlaceIndexEntry {
    pub place: PlaceRecord,
    pub usage: PlaceUsage,
}

/// Événement survenu en un lieu.
#[derive(Debug, Clone)]
pub struct PlaceEvent {
    pub kind: EventKind,
    pub date: Option<GenealogicalDate>,
    pub person: Option<PersonId>,
    pub family: Option<FamilyId>,
    pub father: Option<PersonId>,
    pub mother: Option<PersonId>,
}

/// Lieu désigné dans une saisie d'événement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceRef {
    /// Lieu existant, choisi dans la liste.
    Id(Uuid),
    /// Nom saisi : lieu existant s'il est unique, nouveau lieu sinon.
    Name(String),
}

/// Colonnes d'un lieu, préfixées par l'alias `alias`.
pub(crate) fn place_columns(alias: &str) -> String {
    [
        "id",
        "name",
        "locality",
        "city",
        "county",
        "state",
        "country",
        "latitude",
        "longitude",
        "coordinates_source",
        "external_ref",
        "notes",
    ]
    .iter()
    .map(|c| format!("{alias}.{c} AS place_{c}"))
    .collect::<Vec<_>>()
    .join(", ")
}

/// Lit un lieu depuis des colonnes `place_*` ; `None` si absent.
pub(crate) fn row_to_place(row: &sqlx::postgres::PgRow) -> Option<PlaceRecord> {
    let id: Option<Uuid> = row.get("place_id");
    let id = id?;
    let latitude: Option<f64> = row.get("place_latitude");
    let longitude: Option<f64> = row.get("place_longitude");
    let source: Option<String> = row.get("place_coordinates_source");
    Some(PlaceRecord {
        id,
        name: row.get("place_name"),
        locality: row.get("place_locality"),
        city: row.get("place_city"),
        county: row.get("place_county"),
        state: row.get("place_state"),
        country: row.get("place_country"),
        coordinates: match (latitude, longitude) {
            (Some(lat), Some(lon)) => Coordinates::new(lat, lon).ok(),
            _ => None,
        },
        coordinates_source: source.as_deref().and_then(CoordinatesSource::parse),
        external_ref: row.get("place_external_ref"),
        notes: row.get("place_notes"),
    })
}

/// Condition de visibilité d'un événement `e` (voir l'en-tête du module).
/// `$1` est le booléen « peut lire les fiches privées ».
const VISIBLE_EVENT: &str = "($1
    OR (e.person_id IS NOT NULL AND pe.public)
    OR (e.family_id IS NOT NULL AND f.public
        AND (COALESCE(fa.public, false) OR COALESCE(mo.public, false))))";

const EVENT_JOINS: &str = "LEFT JOIN persons pe ON pe.id = e.person_id
    LEFT JOIN families f ON f.id = e.family_id
    LEFT JOIN persons fa ON fa.id = f.father_id
    LEFT JOIN persons mo ON mo.id = f.mother_id";

fn clean(value: &Option<String>) -> Option<&str> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty())
}

pub struct PlaceRepository {
    postgres: PgPool,
}

impl PlaceRepository {
    pub fn new(postgres: PgPool) -> Self {
        Self { postgres }
    }

    pub async fn find_by_id(&self, id: Uuid) -> Result<Option<PlaceRecord>> {
        let row = sqlx::query(&format!(
            "SELECT {} FROM places p WHERE p.id = $1",
            place_columns("p")
        ))
        .bind(id)
        .fetch_optional(&self.postgres)
        .await?;
        Ok(row.as_ref().and_then(row_to_place))
    }

    /// Index paginé des lieux, triés par nom, avec le nombre d'événements
    /// visibles. Renvoie aussi le nombre total de lieux correspondants.
    pub async fn index(
        &self,
        search: &str,
        include_private: bool,
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<PlaceIndexEntry>)> {
        let pattern = format!("%{}%", escape_like(search.trim()));
        let rows = sqlx::query(&format!(
            "WITH visible AS (
                 SELECT e.place_id, e.event_type
                 FROM events e {EVENT_JOINS}
                 WHERE e.place_id IS NOT NULL AND {VISIBLE_EVENT}
             )
             SELECT {columns},
                    count(v.place_id) FILTER (WHERE v.event_type = 'Birth') AS births,
                    count(v.place_id) FILTER (WHERE v.event_type = 'Marriage') AS marriages,
                    count(v.place_id) FILTER (WHERE v.event_type = 'Death') AS deaths,
                    count(*) OVER () AS total_rows
             FROM places p LEFT JOIN visible v ON v.place_id = p.id
             WHERE p.name ILIKE $2 ESCAPE '\\'
             GROUP BY p.id
             HAVING $1 OR count(v.place_id) > 0
             ORDER BY lower(p.name), p.id
             LIMIT $3 OFFSET $4",
            columns = place_columns("p"),
        ))
        .bind(include_private)
        .bind(pattern)
        .bind(limit)
        .bind(offset)
        .fetch_all(&self.postgres)
        .await?;

        let total = rows.first().map(|r| r.get::<i64, _>("total_rows")).unwrap_or(0);
        let entries = rows
            .iter()
            .filter_map(|row| {
                Some(PlaceIndexEntry {
                    place: row_to_place(row)?,
                    usage: PlaceUsage {
                        births: row.get("births"),
                        marriages: row.get("marriages"),
                        deaths: row.get("deaths"),
                    },
                })
            })
            .collect();
        Ok((total, entries))
    }

    /// Nombre d'événements visibles en un lieu.
    pub async fn usage_of(&self, place: Uuid, include_private: bool) -> Result<PlaceUsage> {
        let row = sqlx::query(&format!(
            "SELECT count(*) FILTER (WHERE e.event_type = 'Birth') AS births,
                    count(*) FILTER (WHERE e.event_type = 'Marriage') AS marriages,
                    count(*) FILTER (WHERE e.event_type = 'Death') AS deaths
             FROM events e {EVENT_JOINS}
             WHERE e.place_id = $2 AND {VISIBLE_EVENT}"
        ))
        .bind(include_private)
        .bind(place)
        .fetch_one(&self.postgres)
        .await?;
        Ok(PlaceUsage {
            births: row.get("births"),
            marriages: row.get("marriages"),
            deaths: row.get("deaths"),
        })
    }

    /// Événements visibles survenus en un lieu, par ordre chronologique
    /// (`limit` au plus).
    pub async fn events_at(
        &self,
        place: Uuid,
        include_private: bool,
        limit: i64,
    ) -> Result<Vec<PlaceEvent>> {
        let rows = sqlx::query(&format!(
            "SELECT e.event_type, e.date_type, e.date_value, e.date_granularity,
                    e.date_value_end, e.date_end_granularity,
                    e.person_id, e.family_id, f.father_id, f.mother_id
             FROM events e {EVENT_JOINS}
             WHERE e.place_id = $2 AND {VISIBLE_EVENT}
             ORDER BY e.date_value NULLS LAST, e.event_type
             LIMIT $3"
        ))
        .bind(include_private)
        .bind(place)
        .bind(limit)
        .fetch_all(&self.postgres)
        .await?;
        Ok(rows
            .iter()
            .filter_map(|row| {
                let kind = EventKind::parse(row.get::<String, _>("event_type").as_str())?;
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
                Some(PlaceEvent {
                    kind,
                    date,
                    person: row.get::<Option<Uuid>, _>("person_id").map(PersonId),
                    family: row.get::<Option<Uuid>, _>("family_id").map(FamilyId),
                    father: row.get::<Option<Uuid>, _>("father_id").map(PersonId),
                    mother: row.get::<Option<Uuid>, _>("mother_id").map(PersonId),
                })
            })
            .collect())
    }

    pub async fn create(&self, draft: &PlaceDraft, by: WizardId) -> Result<PlaceRecord> {
        let mut tx = self.postgres.begin().await?;
        let id = insert_place(&mut tx, draft, Some(by)).await?;
        tx.commit().await?;
        self.find_by_id(id)
            .await?
            .ok_or_else(|| anyhow!("lieu introuvable après création"))
    }

    /// Remplace les champs modifiables d'un lieu. `None` s'il n'existe pas.
    pub async fn update(&self, id: Uuid, draft: &PlaceDraft, by: WizardId) -> Result<Option<PlaceRecord>> {
        let result = sqlx::query(
            "UPDATE places SET name = $2, locality = $3, city = $4, county = $5, state = $6,
                 country = $7, latitude = $8, longitude = $9, coordinates_source = $10,
                 external_ref = $11, notes = $12, updated_by = $13, updated_at = NOW()
             WHERE id = $1",
        )
        .bind(id)
        .bind(draft.name.trim())
        .bind(clean(&draft.locality))
        .bind(clean(&draft.city))
        .bind(clean(&draft.county))
        .bind(clean(&draft.state))
        .bind(clean(&draft.country))
        .bind(draft.coordinates.map(|c| c.latitude))
        .bind(draft.coordinates.map(|c| c.longitude))
        .bind(draft.coordinates.and(draft.coordinates_source).map(|s| s.as_str()))
        .bind(clean(&draft.external_ref))
        .bind(clean(&draft.notes))
        .bind(by.0)
        .execute(&self.postgres)
        .await?;
        if result.rows_affected() == 0 {
            return Ok(None);
        }
        self.find_by_id(id).await
    }

    /// Fusionne `source` dans `target` : les événements de `source` passent
    /// à `target`, puis `source` est supprimé. Renvoie le nombre
    /// d'événements déplacés.
    pub async fn merge(&self, source: Uuid, target: Uuid) -> Result<u64> {
        if source == target {
            return Err(anyhow!("un lieu ne peut pas être fusionné avec lui-même"));
        }
        let mut tx = self.postgres.begin().await?;
        let found: i64 = sqlx::query_scalar("SELECT count(*) FROM places WHERE id = ANY($1)")
            .bind([source, target])
            .fetch_one(&mut *tx)
            .await?;
        if found != 2 {
            return Err(anyhow!("lieu introuvable"));
        }
        let moved = sqlx::query("UPDATE events SET place_id = $2 WHERE place_id = $1")
            .bind(source)
            .bind(target)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        sqlx::query("DELETE FROM places WHERE id = $1")
            .bind(source)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(moved)
    }
}

async fn insert_place(
    tx: &mut Transaction<'_, Postgres>,
    draft: &PlaceDraft,
    by: Option<WizardId>,
) -> Result<Uuid> {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO places (id, name, locality, city, county, state, country, latitude,
                             longitude, coordinates_source, external_ref, notes, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(id)
    .bind(draft.name.trim())
    .bind(clean(&draft.locality))
    .bind(clean(&draft.city))
    .bind(clean(&draft.county))
    .bind(clean(&draft.state))
    .bind(clean(&draft.country))
    .bind(draft.coordinates.map(|c| c.latitude))
    .bind(draft.coordinates.map(|c| c.longitude))
    .bind(draft.coordinates.and(draft.coordinates_source).map(|s| s.as_str()))
    .bind(clean(&draft.external_ref))
    .bind(clean(&draft.notes))
    .bind(by.map(|w| w.0))
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

/// Résout le lieu d'une saisie d'événement, dans la transaction de
/// l'événement : identifiant vérifié, ou nom retrouvé s'il est unique, ou
/// nouveau lieu. Un nom porté par plusieurs lieux est refusé.
pub(crate) async fn resolve_place(
    tx: &mut Transaction<'_, Postgres>,
    place: &PlaceRef,
    by: WizardId,
) -> Result<Uuid> {
    match place {
        PlaceRef::Id(id) => {
            let exists: Option<Uuid> = sqlx::query_scalar("SELECT id FROM places WHERE id = $1")
                .bind(id)
                .fetch_optional(&mut **tx)
                .await?;
            exists.ok_or_else(|| anyhow!("Lieu introuvable"))
        }
        PlaceRef::Name(name) => {
            let name = name.trim();
            let matches: Vec<Uuid> =
                sqlx::query_scalar("SELECT id FROM places WHERE lower(name) = lower($1) LIMIT 2")
                    .bind(name)
                    .fetch_all(&mut **tx)
                    .await?;
            match matches.as_slice() {
                [] => {
                    let draft = PlaceDraft {
                        name: name.to_string(),
                        ..Default::default()
                    };
                    insert_place(tx, &draft, Some(by)).await
                }
                [id] => Ok(*id),
                _ => Err(anyhow!(
                    "Plusieurs lieux s'appellent « {name} » : choisissez-le dans la liste"
                )),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coordonnees_valides() {
        let c = Coordinates::new(45.764043, 4.835659).unwrap();
        assert_eq!((c.latitude(), c.longitude()), (45.764043, 4.835659));
        assert!(Coordinates::new(-90.0, 180.0).is_ok());
    }

    #[test]
    fn coordonnees_hors_bornes() {
        assert!(Coordinates::new(90.0001, 0.0).is_err());
        assert!(Coordinates::new(0.0, -180.5).is_err());
        assert!(Coordinates::new(f64::NAN, 0.0).is_err());
        assert!(Coordinates::new(0.0, f64::INFINITY).is_err());
    }

    #[test]
    fn origine_des_coordonnees() {
        for s in [CoordinatesSource::Manual, CoordinatesSource::Nominatim] {
            assert_eq!(CoordinatesSource::parse(s.as_str()), Some(s));
        }
        assert_eq!(CoordinatesSource::parse("gps"), None);
    }

    #[test]
    fn colonnes_prefixees() {
        let cols = place_columns("p");
        assert!(cols.starts_with("p.id AS place_id, p.name AS place_name"));
        assert!(cols.contains("p.latitude AS place_latitude"));
    }

    #[test]
    fn total_des_evenements() {
        let usage = PlaceUsage {
            births: 3,
            marriages: 1,
            deaths: 2,
        };
        assert_eq!(usage.total(), 6);
    }
}
