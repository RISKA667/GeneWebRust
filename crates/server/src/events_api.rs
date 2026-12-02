//! Événements datés dans l'API : naissance et décès des personnes, mariage
//! des familles, avec lieu, notes et sources.
//!
//! Lecture : champs `birth` et `death` de chaque personne, chargés par lots
//! (DataLoader) pour qu'une liste de 50 personnes coûte deux requêtes SQL et
//! non cent. Écriture : mutations réservées aux rédacteurs.

use std::collections::HashMap;
use std::sync::Arc;

use async_graphql::dataloader::{DataLoader, Loader};
use async_graphql::{ComplexObject, Context, Enum, InputObject, Object, SimpleObject, ID};
use database::{
    DatabasePool, EventDraft, EventKind, EventOwner, EventRecord, EventRepository,
    FamilyRepository, PersonRepository, PlaceRef, SourceDraft, SourceRecord,
};
use genealogy_types::dates::{parse_date, DateQualifier, GenealogicalDate};
use genealogy_types::{FamilyId, PersonId};
use sqlx::PgPool;

use crate::graphql::{parse_uuid, require_writer, PersonPayload};
use crate::places_api::PlacePayload;

// ---------------------------------------------------------------- Lecture

#[derive(Enum, Clone, Copy, PartialEq, Eq)]
#[graphql(name = "DateQualifier")]
pub enum DateQualifierGql {
    Exact,
    About,
    Before,
    After,
    Between,
}

impl From<DateQualifier> for DateQualifierGql {
    fn from(value: DateQualifier) -> Self {
        match value {
            DateQualifier::Exact => Self::Exact,
            DateQualifier::About => Self::About,
            DateQualifier::Before => Self::Before,
            DateQualifier::After => Self::After,
            DateQualifier::Between => Self::Between,
        }
    }
}

/// Date généalogique, avec ses formes affichables en français.
#[derive(SimpleObject, Clone)]
#[graphql(name = "GenealogicalDate")]
pub struct DatePayload {
    /// « 12 mars 1850 », « vers 1850 », « entre 1850 et 1852 ».
    display: String,
    /// Forme à insérer dans une phrase : « le 12 mars 1850 », « en 1850 ».
    phrase: String,
    qualifier: DateQualifierGql,
    year: i32,
    month: Option<u32>,
    day: Option<u32>,
    /// Fin de l'intervalle, pour « entre … et … ».
    end_year: Option<i32>,
}

impl From<GenealogicalDate> for DatePayload {
    fn from(date: GenealogicalDate) -> Self {
        Self {
            display: date.to_french(),
            phrase: date.to_french_phrase(),
            qualifier: date.qualifier().into(),
            year: date.year(),
            month: date.start().month(),
            day: date.start().day(),
            end_year: date.end().map(|e| e.year()),
        }
    }
}

#[derive(SimpleObject, Clone)]
#[graphql(name = "Source")]
pub struct SourcePayload {
    id: ID,
    title: String,
    author: Option<String>,
    /// Référence : acte, registre, page…
    publication_info: Option<String>,
    /// Lieu de conservation : archives, bibliothèque…
    repository: Option<String>,
    notes: Option<String>,
}

impl From<SourceRecord> for SourcePayload {
    fn from(s: SourceRecord) -> Self {
        Self {
            id: ID::from(s.id.to_string()),
            title: s.title,
            author: s.author,
            publication_info: s.publication_info,
            repository: s.repository,
            notes: s.notes,
        }
    }
}

#[derive(Enum, Clone, Copy, PartialEq, Eq)]
pub enum EventKindGql {
    Birth,
    Death,
    Marriage,
}

impl From<EventKind> for EventKindGql {
    fn from(value: EventKind) -> Self {
        match value {
            EventKind::Birth => Self::Birth,
            EventKind::Death => Self::Death,
            EventKind::Marriage => Self::Marriage,
        }
    }
}

#[derive(SimpleObject, Clone)]
#[graphql(name = "LifeEvent")]
pub struct EventPayload {
    id: ID,
    kind: EventKindGql,
    date: Option<DatePayload>,
    /// Lieu de l'événement, avec son identifiant et ses coordonnées.
    place: Option<PlacePayload>,
    notes: Option<String>,
    sources: Vec<SourcePayload>,
}

impl From<EventRecord> for EventPayload {
    fn from(e: EventRecord) -> Self {
        Self {
            id: ID::from(e.id.to_string()),
            kind: e.kind.into(),
            date: e.date.map(Into::into),
            place: e.place.map(Into::into),
            notes: e.notes,
            sources: e.sources.into_iter().map(Into::into).collect(),
        }
    }
}

/// Naissance et décès d'une personne.
#[derive(Clone, Default)]
pub struct PersonEvents {
    birth: Option<EventRecord>,
    death: Option<EventRecord>,
}

/// Chargement groupé des naissances et décès.
pub struct PersonEventsLoader {
    postgres: PgPool,
}

impl PersonEventsLoader {
    pub fn data_loader(postgres: PgPool) -> DataLoader<Self> {
        DataLoader::new(Self { postgres }, tokio::spawn)
    }
}

impl Loader<PersonId> for PersonEventsLoader {
    type Value = PersonEvents;
    type Error = Arc<String>;

    async fn load(&self, keys: &[PersonId]) -> Result<HashMap<PersonId, PersonEvents>, Arc<String>> {
        let records = EventRepository::new(self.postgres.clone())
            .for_persons(keys, &[EventKind::Birth, EventKind::Death])
            .await
            .map_err(|err| Arc::new(err.to_string()))?;
        let mut map: HashMap<PersonId, PersonEvents> = HashMap::new();
        for record in records {
            if let EventOwner::Person(person) = record.owner {
                let entry = map.entry(person).or_default();
                match record.kind {
                    EventKind::Birth => entry.birth = Some(record),
                    EventKind::Death => entry.death = Some(record),
                    EventKind::Marriage => {}
                }
            }
        }
        Ok(map)
    }
}

async fn person_events(ctx: &Context<'_>, id: PersonId) -> async_graphql::Result<PersonEvents> {
    let loader = ctx.data::<DataLoader<PersonEventsLoader>>()?;
    Ok(loader
        .load_one(id)
        .await
        .map_err(|err| async_graphql::Error::new(err.as_str()))?
        .unwrap_or_default())
}

#[ComplexObject]
impl PersonPayload {
    /// Naissance (date, lieu, sources). La fiche étant visible, ses
    /// événements le sont aussi.
    async fn birth(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<EventPayload>> {
        Ok(person_events(ctx, self.person_id).await?.birth.map(Into::into))
    }

    /// Décès (date, lieu, sources).
    async fn death(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<EventPayload>> {
        Ok(person_events(ctx, self.person_id).await?.death.map(Into::into))
    }
}

/// Mariages des familles données, indexés par famille.
pub async fn marriages(
    db: &DatabasePool,
    families: &[FamilyId],
) -> async_graphql::Result<HashMap<FamilyId, EventPayload>> {
    Ok(EventRepository::new(db.postgres.clone())
        .for_families(families, &[EventKind::Marriage])
        .await?
        .into_iter()
        .filter_map(|record| match record.owner {
            EventOwner::Family(id) => Some((id, record.into())),
            EventOwner::Person(_) => None,
        })
        .collect())
}

// ---------------------------------------------------------------- Écriture

pub const MAX_SOURCES: usize = 20;
const MAX_PLACE: usize = 255;
const MAX_NOTES: usize = 5000;
const MAX_TITLE: usize = 500;
const MAX_SHORT: usize = 255;
const MAX_REFERENCE: usize = 2000;

#[derive(InputObject, Clone, Default)]
pub struct SourceInput {
    pub title: String,
    pub author: Option<String>,
    pub publication_info: Option<String>,
    pub repository: Option<String>,
    pub notes: Option<String>,
}

/// Contenu d'un événement. La date est saisie en texte libre (« 12/03/1850 »,
/// « vers 1850 », « entre 1850 et 1852 »…). Le lieu se désigne par son
/// identifiant (`placeId`, prioritaire) ou par son nom (`place`) : un nom
/// connu d'un seul lieu le désigne, un nom inconnu crée un lieu, un nom
/// porté par plusieurs lieux est refusé. Les sources fournies remplacent
/// les précédentes.
#[derive(InputObject, Clone, Default)]
pub struct EventInput {
    pub date: Option<String>,
    pub place_id: Option<ID>,
    pub place: Option<String>,
    pub notes: Option<String>,
    #[graphql(default)]
    pub sources: Vec<SourceInput>,
}

#[derive(Enum, Clone, Copy, PartialEq, Eq)]
pub enum PersonEventKind {
    Birth,
    Death,
}

impl From<PersonEventKind> for EventKind {
    fn from(value: PersonEventKind) -> Self {
        match value {
            PersonEventKind::Birth => EventKind::Birth,
            PersonEventKind::Death => EventKind::Death,
        }
    }
}

fn too_long(field: &str, max: usize) -> String {
    format!("{field} : {max} caractères au plus")
}

fn check_len(value: &Option<String>, field: &str, max: usize) -> Result<(), String> {
    match value {
        Some(v) if v.trim().chars().count() > max => Err(too_long(field, max)),
        _ => Ok(()),
    }
}

/// Valide une saisie et la convertit pour le stockage. Les messages sont
/// destinés à l'utilisateur.
pub fn validate_event_input(input: &EventInput) -> Result<EventDraft, String> {
    let date = match input.date.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(text) => Some(parse_date(text).map_err(|err| format!("Date : {err}"))?),
    };
    check_len(&input.place, "Lieu", MAX_PLACE)?;
    check_len(&input.notes, "Notes", MAX_NOTES)?;
    if input.sources.len() > MAX_SOURCES {
        return Err(format!("{MAX_SOURCES} sources au plus par événement"));
    }
    let mut sources = Vec::with_capacity(input.sources.len());
    for (index, source) in input.sources.iter().enumerate() {
        let n = index + 1;
        let title = source.title.trim();
        if title.is_empty() {
            return Err(format!("Source {n} : le titre est obligatoire"));
        }
        if title.chars().count() > MAX_TITLE {
            return Err(too_long(&format!("Source {n}, titre"), MAX_TITLE));
        }
        check_len(&source.author, &format!("Source {n}, auteur"), MAX_SHORT)?;
        check_len(&source.repository, &format!("Source {n}, dépôt"), MAX_SHORT)?;
        check_len(&source.publication_info, &format!("Source {n}, référence"), MAX_REFERENCE)?;
        check_len(&source.notes, &format!("Source {n}, notes"), MAX_NOTES)?;
        sources.push(SourceDraft {
            title: title.to_string(),
            author: source.author.clone(),
            publication_info: source.publication_info.clone(),
            repository: source.repository.clone(),
            notes: source.notes.clone(),
        });
    }
    let place = match (&input.place_id, input.place.as_deref().map(str::trim)) {
        (Some(id), _) => Some(PlaceRef::Id(
            uuid::Uuid::parse_str(id.as_str()).map_err(|_| "Lieu : identifiant invalide".to_string())?,
        )),
        (None, Some(name)) if !name.is_empty() => Some(PlaceRef::Name(name.to_string())),
        _ => None,
    };
    Ok(EventDraft {
        date,
        place,
        notes: input.notes.clone(),
        sources,
    })
}

#[derive(Default)]
pub struct EventMutation;

#[Object]
impl EventMutation {
    /// Enregistre (ou remplace) la naissance ou le décès d'une personne.
    async fn set_person_event(
        &self,
        ctx: &Context<'_>,
        person_id: ID,
        kind: PersonEventKind,
        input: EventInput,
    ) -> async_graphql::Result<EventPayload> {
        let writer = require_writer(ctx)?;
        let draft = validate_event_input(&input).map_err(async_graphql::Error::new)?;
        let db = ctx.data::<DatabasePool>()?.clone();
        let id = PersonId(parse_uuid(&person_id)?);
        if PersonRepository::new(db.clone()).find_by_id(id).await?.is_none() {
            return Err(async_graphql::Error::new("Personne introuvable"));
        }
        let record = EventRepository::new(db.postgres.clone())
            .set(EventOwner::Person(id), kind.into(), &draft, writer)
            .await?;
        Ok(record.into())
    }

    /// Supprime la naissance ou le décès d'une personne. Renvoie `false`
    /// s'il n'y en avait pas.
    async fn clear_person_event(
        &self,
        ctx: &Context<'_>,
        person_id: ID,
        kind: PersonEventKind,
    ) -> async_graphql::Result<bool> {
        let _writer = require_writer(ctx)?;
        let db = ctx.data::<DatabasePool>()?;
        Ok(EventRepository::new(db.postgres.clone())
            .clear(EventOwner::Person(PersonId(parse_uuid(&person_id)?)), kind.into())
            .await?)
    }

    /// Enregistre (ou remplace) le mariage d'une famille.
    async fn set_marriage(
        &self,
        ctx: &Context<'_>,
        family_id: ID,
        input: EventInput,
    ) -> async_graphql::Result<EventPayload> {
        let writer = require_writer(ctx)?;
        let draft = validate_event_input(&input).map_err(async_graphql::Error::new)?;
        let db = ctx.data::<DatabasePool>()?.clone();
        let id = FamilyId(parse_uuid(&family_id)?);
        if FamilyRepository::new(db.clone()).find_by_id(id).await?.is_none() {
            return Err(async_graphql::Error::new("Famille introuvable"));
        }
        let record = EventRepository::new(db.postgres.clone())
            .set(EventOwner::Family(id), EventKind::Marriage, &draft, writer)
            .await?;
        Ok(record.into())
    }

    /// Supprime le mariage d'une famille.
    async fn clear_marriage(&self, ctx: &Context<'_>, family_id: ID) -> async_graphql::Result<bool> {
        let _writer = require_writer(ctx)?;
        let db = ctx.data::<DatabasePool>()?;
        Ok(EventRepository::new(db.postgres.clone())
            .clear(
                EventOwner::Family(FamilyId(parse_uuid(&family_id)?)),
                EventKind::Marriage,
            )
            .await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(date: &str) -> EventInput {
        EventInput {
            date: Some(date.into()),
            ..Default::default()
        }
    }

    #[test]
    fn saisie_complete() {
        let draft = validate_event_input(&EventInput {
            date: Some("vers 1850".into()),
            place: Some("Lyon, Rhône".into()),
            notes: Some("Selon le registre paroissial".into()),
            sources: vec![SourceInput {
                title: " Registre des baptêmes ".into(),
                repository: Some("AD69".into()),
                ..Default::default()
            }],
            ..Default::default()
        })
        .unwrap();
        assert_eq!(draft.date.unwrap().to_french(), "vers 1850");
        assert_eq!(draft.sources[0].title, "Registre des baptêmes");
    }

    #[test]
    fn lieu_par_identifiant_ou_par_nom() {
        let id = uuid::Uuid::new_v4();
        let by_id = validate_event_input(&EventInput {
            place_id: Some(ID::from(id.to_string())),
            place: Some("ignoré".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(by_id.place, Some(PlaceRef::Id(id)));
        let by_name = validate_event_input(&EventInput {
            place: Some(" Lyon ".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(by_name.place, Some(PlaceRef::Name("Lyon".into())));
        let empty = validate_event_input(&EventInput {
            place: Some("  ".into()),
            ..Default::default()
        })
        .unwrap();
        assert_eq!(empty.place, None);
        let bad = validate_event_input(&EventInput {
            place_id: Some(ID::from("pas-un-uuid")),
            ..Default::default()
        });
        assert_eq!(bad.unwrap_err(), "Lieu : identifiant invalide");
    }

    #[test]
    fn date_vide_ou_absente() {
        assert!(validate_event_input(&input("  ")).unwrap().date.is_none());
        assert!(validate_event_input(&EventInput::default()).unwrap().date.is_none());
    }

    #[test]
    fn date_invalide_avec_message_explicite() {
        let err = validate_event_input(&input("31/02/1850")).unwrap_err();
        assert!(err.starts_with("Date : "), "{err}");
        let err = validate_event_input(&input("l'an dernier")).unwrap_err();
        assert!(err.contains("Exemples"), "{err}");
    }

    #[test]
    fn sources_validees() {
        let mut i = EventInput::default();
        i.sources.push(SourceInput {
            title: "   ".into(),
            ..Default::default()
        });
        assert_eq!(validate_event_input(&i).unwrap_err(), "Source 1 : le titre est obligatoire");

        let i = EventInput {
            sources: vec![
                SourceInput {
                    title: "x".into(),
                    ..Default::default()
                };
                MAX_SOURCES + 1
            ],
            ..Default::default()
        };
        assert!(validate_event_input(&i).is_err());
    }

    #[test]
    fn longueurs_bornees() {
        let i = EventInput {
            place: Some("x".repeat(MAX_PLACE + 1)),
            ..Default::default()
        };
        assert_eq!(validate_event_input(&i).unwrap_err(), "Lieu : 255 caractères au plus");
    }

    #[test]
    fn date_exposee_en_francais() {
        let payload = DatePayload::from(parse_date("12/03/1850").unwrap());
        assert_eq!(payload.display, "12 mars 1850");
        assert_eq!(payload.phrase, "le 12 mars 1850");
        assert_eq!((payload.year, payload.month, payload.day), (1850, Some(3), Some(12)));
        let between = DatePayload::from(parse_date("entre 1850 et 1852").unwrap());
        assert_eq!(between.end_year, Some(1852));
    }
}
