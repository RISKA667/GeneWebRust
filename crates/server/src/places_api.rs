//! Lieux dans l'API : index de tous les lieux de l'arbre, fiche d'un lieu
//! (coordonnées et événements), édition, fusion et géocodage.

use std::collections::HashMap;
use std::sync::Arc;

use async_graphql::{Context, Enum, InputObject, Object, SimpleObject, ID};
use auth::Viewer;
use database::{
    Coordinates, CoordinatesSource, DatabasePool, EventKind, PersonRepository, PlaceDraft,
    PlaceRecord, PlaceRepository, PlaceUsage,
};
use genealogy_types::PersonId;
use uuid::Uuid;

use crate::events_api::{DatePayload, EventKindGql};
use crate::geocoder::{GeocodeCandidate, Geocoder};
use crate::graphql::{parse_uuid, require_writer, PersonPayload};

/// Service de géocodage, s'il est configuré.
#[derive(Clone, Default)]
pub struct GeocoderHandle(pub Option<Arc<Geocoder>>);

static ANONYMOUS: Viewer = Viewer::Anonymous;

fn viewer<'a>(ctx: &Context<'a>) -> &'a Viewer {
    ctx.data_opt::<Viewer>().unwrap_or(&ANONYMOUS)
}

pub const MAX_PAGE: i32 = 200;
pub const MAX_PLACE_EVENTS: i32 = 500;

#[derive(Enum, Clone, Copy, PartialEq, Eq)]
#[graphql(name = "CoordinatesSource")]
pub enum CoordinatesSourceGql {
    /// Coordonnées saisies par un wizard.
    Manual,
    /// Coordonnées issues du géocodage OpenStreetMap (Nominatim).
    Nominatim,
}

impl From<CoordinatesSource> for CoordinatesSourceGql {
    fn from(value: CoordinatesSource) -> Self {
        match value {
            CoordinatesSource::Manual => Self::Manual,
            CoordinatesSource::Nominatim => Self::Nominatim,
        }
    }
}

impl From<CoordinatesSourceGql> for CoordinatesSource {
    fn from(value: CoordinatesSourceGql) -> Self {
        match value {
            CoordinatesSourceGql::Manual => Self::Manual,
            CoordinatesSourceGql::Nominatim => Self::Nominatim,
        }
    }
}

/// Lieu, désigné par son identifiant propre.
#[derive(SimpleObject, Clone)]
#[graphql(name = "Place")]
pub struct PlacePayload {
    id: ID,
    name: String,
    /// Lieu-dit, hameau, quartier.
    locality: Option<String>,
    /// Commune.
    city: Option<String>,
    /// Département, comté.
    county: Option<String>,
    /// Région, État, province.
    state: Option<String>,
    country: Option<String>,
    /// Latitude WGS 84 en degrés décimaux.
    latitude: Option<f64>,
    /// Longitude WGS 84 en degrés décimaux.
    longitude: Option<f64>,
    coordinates_source: Option<CoordinatesSourceGql>,
    /// Référence OpenStreetMap (« osm:relation/120965 »).
    external_ref: Option<String>,
    /// Lien vers le lieu sur openstreetmap.org.
    map_url: Option<String>,
    notes: Option<String>,
}

/// Lien openstreetmap.org : l'objet OSM s'il est connu, sinon un repère
/// aux coordonnées.
pub fn map_url(record: &PlaceRecord) -> Option<String> {
    if let Some((kind, id)) = record
        .external_ref
        .as_deref()
        .and_then(|r| r.strip_prefix("osm:"))
        .and_then(|r| r.split_once('/'))
    {
        if matches!(kind, "node" | "way" | "relation") && id.bytes().all(|b| b.is_ascii_digit()) {
            return Some(format!("https://www.openstreetmap.org/{kind}/{id}"));
        }
    }
    record.coordinates.map(|c| {
        format!(
            "https://www.openstreetmap.org/?mlat={lat:.6}&mlon={lon:.6}#map=14/{lat:.6}/{lon:.6}",
            lat = c.latitude(),
            lon = c.longitude()
        )
    })
}

impl From<PlaceRecord> for PlacePayload {
    fn from(p: PlaceRecord) -> Self {
        let map_url = map_url(&p);
        Self {
            id: ID::from(p.id.to_string()),
            name: p.name,
            locality: p.locality,
            city: p.city,
            county: p.county,
            state: p.state,
            country: p.country,
            latitude: p.coordinates.map(|c| c.latitude()),
            longitude: p.coordinates.map(|c| c.longitude()),
            coordinates_source: p.coordinates_source.map(Into::into),
            external_ref: p.external_ref,
            map_url,
            notes: p.notes,
        }
    }
}

#[derive(SimpleObject)]
pub struct PlaceIndexEntry {
    place: PlacePayload,
    births: i64,
    marriages: i64,
    deaths: i64,
    /// Nombre total d'événements visibles en ce lieu.
    total: i64,
}

#[derive(SimpleObject)]
pub struct PlaceIndexPage {
    /// Nombre de lieux correspondant à la recherche.
    total: i64,
    entries: Vec<PlaceIndexEntry>,
}

/// Événement survenu en un lieu, avec les personnes concernées visibles.
#[derive(SimpleObject)]
pub struct PlaceEventPayload {
    kind: EventKindGql,
    date: Option<DatePayload>,
    /// La personne (naissance, décès) ou les conjoints (mariage).
    persons: Vec<PersonPayload>,
}

#[derive(SimpleObject)]
pub struct PlaceDetails {
    place: PlacePayload,
    births: i64,
    marriages: i64,
    deaths: i64,
    total: i64,
    /// Événements par ordre chronologique (`eventLimit` au plus).
    events: Vec<PlaceEventPayload>,
}

#[derive(SimpleObject)]
#[graphql(name = "GeocodeCandidate")]
pub struct GeocodeCandidatePayload {
    label: String,
    latitude: f64,
    longitude: f64,
    locality: Option<String>,
    city: Option<String>,
    county: Option<String>,
    state: Option<String>,
    country: Option<String>,
    external_ref: Option<String>,
}

impl From<GeocodeCandidate> for GeocodeCandidatePayload {
    fn from(c: GeocodeCandidate) -> Self {
        Self {
            label: c.label,
            latitude: c.latitude,
            longitude: c.longitude,
            locality: c.locality,
            city: c.city,
            county: c.county,
            state: c.state,
            country: c.country,
            external_ref: c.external_ref,
        }
    }
}

fn counts(usage: PlaceUsage) -> (i64, i64, i64, i64) {
    (usage.births, usage.marriages, usage.deaths, usage.total())
}

#[derive(Default)]
pub struct PlaceQuery;

#[Object]
impl PlaceQuery {
    /// Index des lieux mentionnés dans l'arbre, par ordre alphabétique, avec
    /// le nombre de naissances, mariages et décès visibles. Un visiteur ne
    /// voit que les lieux portant au moins un événement visible.
    // Entrées légères (lieu + compteurs) : un quart du coût d'un champ par
    // entrée, pour qu'une page de 200 lieux reste sous la limite.
    #[graphql(complexity = "10 + (limit.clamp(1, MAX_PAGE) as usize) * child_complexity / 4")]
    async fn places(
        &self,
        ctx: &Context<'_>,
        #[graphql(default)] search: String,
        #[graphql(default = 50)] limit: i32,
        #[graphql(default)] offset: i32,
    ) -> async_graphql::Result<PlaceIndexPage> {
        let viewer = viewer(ctx);
        let db = ctx.data::<DatabasePool>()?;
        let limit = limit.clamp(1, MAX_PAGE) as i64;
        let offset = offset.max(0) as i64;
        let (total, entries) = PlaceRepository::new(db.postgres.clone())
            .index(&search, viewer.can_read_private(), limit, offset)
            .await?;
        Ok(PlaceIndexPage {
            total,
            entries: entries
                .into_iter()
                .map(|e| {
                    let (births, marriages, deaths, total) = counts(e.usage);
                    PlaceIndexEntry {
                        place: e.place.into(),
                        births,
                        marriages,
                        deaths,
                        total,
                    }
                })
                .collect(),
        })
    }

    /// Fiche d'un lieu. `null` s'il n'existe pas ou si aucun de ses
    /// événements n'est visible pour l'auteur de la requête.
    #[graphql(complexity = "50 + (event_limit.clamp(1, MAX_PLACE_EVENTS) as usize) * child_complexity / 10")]
    async fn place(
        &self,
        ctx: &Context<'_>,
        id: ID,
        #[graphql(default = 200)] event_limit: i32,
    ) -> async_graphql::Result<Option<PlaceDetails>> {
        let viewer = viewer(ctx);
        let include_private = viewer.can_read_private();
        let db = ctx.data::<DatabasePool>()?.clone();
        let places = PlaceRepository::new(db.postgres.clone());
        let id = parse_uuid(&id)?;
        let Some(record) = places.find_by_id(id).await? else {
            return Ok(None);
        };
        let usage = places.usage_of(id, include_private).await?;
        if usage.total() == 0 && !include_private {
            return Ok(None);
        }
        let limit = event_limit.clamp(1, MAX_PLACE_EVENTS) as i64;
        let events = places.events_at(id, include_private, limit).await?;

        // Personnes concernées, chargées en une fois puis filtrées.
        let mut wanted: Vec<PersonId> = Vec::new();
        for e in &events {
            for p in [e.person, e.father, e.mother].into_iter().flatten() {
                if !wanted.contains(&p) {
                    wanted.push(p);
                }
            }
        }
        let persons: HashMap<PersonId, PersonPayload> = PersonRepository::new(db)
            .find_many(&wanted)
            .await?
            .into_iter()
            .filter(|p| viewer.can_see(p.public))
            .map(|p| (p.id, PersonPayload::for_viewer(p, viewer)))
            .collect();

        let events = events
            .into_iter()
            .filter_map(|e| {
                let ids = match e.kind {
                    EventKind::Marriage => vec![e.father, e.mother],
                    _ => vec![e.person],
                };
                let people: Vec<PersonPayload> = ids
                    .into_iter()
                    .flatten()
                    .filter_map(|id| persons.get(&id).cloned())
                    .collect();
                (!people.is_empty()).then(|| PlaceEventPayload {
                    kind: e.kind.into(),
                    date: e.date.map(Into::into),
                    persons: people,
                })
            })
            .collect();

        let (births, marriages, deaths, total) = counts(usage);
        Ok(Some(PlaceDetails {
            place: record.into(),
            births,
            marriages,
            deaths,
            total,
            events,
        }))
    }

    /// Le géocodage (recherche de coordonnées) est-il disponible ?
    async fn geocoder_enabled(&self, ctx: &Context<'_>) -> bool {
        ctx.data_opt::<GeocoderHandle>()
            .is_some_and(|h| h.0.is_some())
    }
}

#[derive(InputObject, Clone, Default)]
pub struct PlaceInput {
    pub name: String,
    pub locality: Option<String>,
    pub city: Option<String>,
    pub county: Option<String>,
    pub state: Option<String>,
    pub country: Option<String>,
    /// Degrés décimaux WGS 84, avec `longitude`.
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    /// `MANUAL` par défaut.
    pub coordinates_source: Option<CoordinatesSourceGql>,
    pub external_ref: Option<String>,
    pub notes: Option<String>,
}

fn check(value: &Option<String>, field: &str, max: usize) -> Result<(), String> {
    match value {
        Some(v) if v.trim().chars().count() > max => Err(format!("{field} : {max} caractères au plus")),
        _ => Ok(()),
    }
}

/// Valide une saisie de lieu. Les messages sont destinés à l'utilisateur.
pub fn validate_place_input(input: &PlaceInput) -> Result<PlaceDraft, String> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err("Le nom du lieu est obligatoire".into());
    }
    if name.chars().count() > 255 {
        return Err("Nom : 255 caractères au plus".into());
    }
    for (value, field) in [
        (&input.locality, "Lieu-dit"),
        (&input.city, "Commune"),
        (&input.county, "Département"),
        (&input.state, "Région"),
        (&input.country, "Pays"),
    ] {
        check(value, field, 255)?;
    }
    check(&input.external_ref, "Référence externe", 100)?;
    check(&input.notes, "Notes", 5000)?;
    let coordinates = match (input.latitude, input.longitude) {
        (Some(lat), Some(lon)) => Some(Coordinates::new(lat, lon).map_err(|e| format!("Coordonnées : {e}"))?),
        (None, None) => None,
        _ => return Err("Latitude et longitude se renseignent ensemble".into()),
    };
    Ok(PlaceDraft {
        name: name.to_string(),
        locality: input.locality.clone(),
        city: input.city.clone(),
        county: input.county.clone(),
        state: input.state.clone(),
        country: input.country.clone(),
        coordinates,
        coordinates_source: coordinates.map(|_| {
            input
                .coordinates_source
                .map(Into::into)
                .unwrap_or(CoordinatesSource::Manual)
        }),
        external_ref: input.external_ref.clone(),
        notes: input.notes.clone(),
    })
}

#[derive(Default)]
pub struct PlaceMutation;

#[Object]
impl PlaceMutation {
    /// Crée un lieu (homonymes autorisés : chaque lieu a son identifiant).
    async fn create_place(&self, ctx: &Context<'_>, input: PlaceInput) -> async_graphql::Result<PlacePayload> {
        let writer = require_writer(ctx)?;
        let draft = validate_place_input(&input).map_err(async_graphql::Error::new)?;
        let db = ctx.data::<DatabasePool>()?;
        Ok(PlaceRepository::new(db.postgres.clone())
            .create(&draft, writer)
            .await?
            .into())
    }

    /// Modifie un lieu : nom, composantes, coordonnées, notes. Tous les
    /// événements qui y renvoient en profitent.
    async fn update_place(
        &self,
        ctx: &Context<'_>,
        id: ID,
        input: PlaceInput,
    ) -> async_graphql::Result<PlacePayload> {
        let writer = require_writer(ctx)?;
        let draft = validate_place_input(&input).map_err(async_graphql::Error::new)?;
        let db = ctx.data::<DatabasePool>()?;
        PlaceRepository::new(db.postgres.clone())
            .update(parse_uuid(&id)?, &draft, writer)
            .await?
            .map(Into::into)
            .ok_or_else(|| async_graphql::Error::new("Lieu introuvable"))
    }

    /// Fusionne un doublon (`sourceId`) dans un lieu (`targetId`) : les
    /// événements du doublon passent au lieu cible, le doublon disparaît.
    async fn merge_places(
        &self,
        ctx: &Context<'_>,
        source_id: ID,
        target_id: ID,
    ) -> async_graphql::Result<PlacePayload> {
        let _writer = require_writer(ctx)?;
        let db = ctx.data::<DatabasePool>()?;
        let repo = PlaceRepository::new(db.postgres.clone());
        let target: Uuid = parse_uuid(&target_id)?;
        repo.merge(parse_uuid(&source_id)?, target)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        repo.find_by_id(target)
            .await?
            .map(Into::into)
            .ok_or_else(|| async_graphql::Error::new("Lieu introuvable"))
    }

    /// Cherche les coordonnées d'un lieu (OpenStreetMap). Réservé aux
    /// rédacteurs : le service public limite le nombre de requêtes.
    async fn geocode_place(
        &self,
        ctx: &Context<'_>,
        query: String,
    ) -> async_graphql::Result<Vec<GeocodeCandidatePayload>> {
        let _writer = require_writer(ctx)?;
        let Some(geocoder) = ctx.data_opt::<GeocoderHandle>().and_then(|h| h.0.clone()) else {
            return Err(async_graphql::Error::new(
                "Géocodage non configuré (variables GEOCODER_URL et GEOCODER_USER_AGENT)",
            ));
        };
        if query.trim().chars().count() > 255 {
            return Err(async_graphql::Error::new("Recherche : 255 caractères au plus"));
        }
        Ok(geocoder
            .search(&query)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
            .into_iter()
            .map(Into::into)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str) -> PlaceInput {
        PlaceInput {
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn lieu_minimal() {
        let draft = validate_place_input(&input("  Saint-Martin, Isère ")).unwrap();
        assert_eq!(draft.name, "Saint-Martin, Isère");
        assert!(draft.coordinates.is_none() && draft.coordinates_source.is_none());
    }

    #[test]
    fn coordonnees_et_origine() {
        let mut i = input("Lyon");
        i.latitude = Some(45.7578137);
        i.longitude = Some(4.8320114);
        let draft = validate_place_input(&i).unwrap();
        assert_eq!(draft.coordinates.unwrap().latitude(), 45.7578137);
        assert_eq!(draft.coordinates_source, Some(CoordinatesSource::Manual));
        i.coordinates_source = Some(CoordinatesSourceGql::Nominatim);
        assert_eq!(
            validate_place_input(&i).unwrap().coordinates_source,
            Some(CoordinatesSource::Nominatim)
        );
    }

    #[test]
    fn saisies_refusees() {
        assert!(validate_place_input(&input("  ")).is_err());
        let mut i = input("Lyon");
        i.latitude = Some(45.0);
        assert_eq!(
            validate_place_input(&i).unwrap_err(),
            "Latitude et longitude se renseignent ensemble"
        );
        i.longitude = Some(200.0);
        assert!(validate_place_input(&i).unwrap_err().starts_with("Coordonnées : "));
    }

    fn record(external_ref: Option<&str>, coords: Option<(f64, f64)>) -> PlaceRecord {
        PlaceRecord {
            id: Uuid::new_v4(),
            name: "Lyon".into(),
            locality: None,
            city: None,
            county: None,
            state: None,
            country: None,
            coordinates: coords.map(|(a, b)| Coordinates::new(a, b).unwrap()),
            coordinates_source: None,
            external_ref: external_ref.map(String::from),
            notes: None,
        }
    }

    #[test]
    fn lien_vers_la_carte() {
        assert_eq!(
            map_url(&record(Some("osm:relation/120965"), None)).as_deref(),
            Some("https://www.openstreetmap.org/relation/120965")
        );
        assert_eq!(
            map_url(&record(None, Some((45.7578137, 4.8320114)))).as_deref(),
            Some("https://www.openstreetmap.org/?mlat=45.757814&mlon=4.832011#map=14/45.757814/4.832011")
        );
        // Référence mal formée : on retombe sur les coordonnées, ou rien.
        assert_eq!(map_url(&record(Some("osm:relation/../x"), None)), None);
        assert_eq!(map_url(&record(None, None)), None);
    }
}
