//! Import et export des formats d'échange (crate `interchange`).
//!
//! L'import se fait en une seule transaction : en cas d'erreur, rien n'est
//! écrit. Les insertions sont groupées (`UNNEST` de tableaux) pour tenir de
//! gros volumes. En mode essai (`dry_run`), tout est exécuté puis annulé.

use std::collections::HashMap;

use anyhow::{anyhow, Result};
use genealogy_types::dates::GenealogicalDate;
use genealogy_types::{FamilyId, PersonId, Sex, WizardId};
use interchange::{Batch, EventRec, FamilyRec, PersonRec, PlaceRec, SourceRec};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::events::{EventKind, EventOwner, EventRepository};

/// Taille des lots d'insertion.
const CHUNK: usize = 5_000;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub persons: usize,
    pub families: usize,
    pub events: usize,
    pub sources: usize,
    pub places_created: usize,
    pub places_reused: usize,
    pub private_persons: usize,
    pub dry_run: bool,
}

fn sex_label(sex: Sex) -> &'static str {
    match sex {
        Sex::Male => "Male",
        Sex::Female => "Female",
        Sex::Unknown => "Unknown",
    }
}

struct EventRow<'a> {
    id: Uuid,
    owner: EventOwner,
    kind: EventKind,
    event: &'a EventRec,
}

/// Lieux : un lieu existant de même nom (unique) est réutilisé ; sinon un
/// lieu est créé. Les coordonnées du fichier complètent un lieu qui n'en a
/// pas.
async fn resolve_places(
    tx: &mut Transaction<'_, Postgres>,
    places: &[&PlaceRec],
    report: &mut ImportReport,
) -> Result<HashMap<String, Uuid>> {
    let mut ids: HashMap<String, Uuid> = HashMap::new();
    for place in places {
        let key = place.name.to_lowercase();
        if ids.contains_key(&key) {
            continue;
        }
        let existing: Vec<Uuid> =
            sqlx::query_scalar("SELECT id FROM places WHERE lower(name) = lower($1) LIMIT 2")
                .bind(&place.name)
                .fetch_all(&mut **tx)
                .await?;
        let id = match existing.as_slice() {
            [id] => {
                report.places_reused += 1;
                if let (Some(lat), Some(lon)) = (place.latitude, place.longitude) {
                    sqlx::query(
                        "UPDATE places SET latitude = $2, longitude = $3, coordinates_source = 'manual'
                         WHERE id = $1 AND latitude IS NULL",
                    )
                    .bind(id)
                    .bind(lat)
                    .bind(lon)
                    .execute(&mut **tx)
                    .await?;
                }
                *id
            }
            _ => {
                let id = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO places (id, name, latitude, longitude, coordinates_source)
                     VALUES ($1, $2, $3, $4, $5)",
                )
                .bind(id)
                .bind(&place.name)
                .bind(place.latitude.filter(|_| place.longitude.is_some()))
                .bind(place.longitude.filter(|_| place.latitude.is_some()))
                .bind(
                    (place.latitude.is_some() && place.longitude.is_some()).then_some("manual"),
                )
                .execute(&mut **tx)
                .await?;
                report.places_created += 1;
                id
            }
        };
        ids.insert(key, id);
    }
    Ok(ids)
}

/// Importe un lot. `allow_nonempty` : accepter une base contenant déjà des
/// personnes (l'import crée toujours de nouvelles fiches, sans fusion).
pub async fn import_batch(
    pool: &PgPool,
    batch: &Batch,
    by: Option<WizardId>,
    allow_nonempty: bool,
    dry_run: bool,
) -> Result<ImportReport> {
    let mut report = ImportReport {
        dry_run,
        ..Default::default()
    };
    let mut tx = pool.begin().await?;
    if !allow_nonempty {
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM persons")
            .fetch_one(&mut *tx)
            .await?;
        if count > 0 {
            return Err(anyhow!(
                "la base contient déjà {count} personnes : l'import créerait des doublons \
                 (relancer avec --allow-nonempty pour l'accepter)"
            ));
        }
    }

    // Personnes.
    let person_ids: HashMap<&str, Uuid> = batch
        .persons
        .iter()
        .map(|p| (p.key.as_str(), Uuid::new_v4()))
        .collect();
    for chunk in batch.persons.chunks(CHUNK) {
        let ids: Vec<Uuid> = chunk.iter().map(|p| person_ids[p.key.as_str()]).collect();
        let first: Vec<String> = chunk.iter().map(|p| p.first_name.clone()).collect();
        let surname: Vec<String> = chunk.iter().map(|p| p.surname.clone()).collect();
        let prefix: Vec<Option<String>> = chunk.iter().map(|p| p.surname_prefix.clone()).collect();
        let sex: Vec<&str> = chunk.iter().map(|p| sex_label(p.sex)).collect();
        let public: Vec<bool> = chunk.iter().map(|p| p.private != Some(true)).collect();
        let nicknames: Vec<String> = chunk.iter().map(|p| p.nicknames.join("\u{1F}")).collect();
        let notes: Vec<Option<String>> = chunk.iter().map(|p| p.notes.clone()).collect();
        sqlx::query(
            r#"
            INSERT INTO persons (id, first_name, surname, surname_prefix, sex, public, nicknames, notes, updated_by)
            SELECT u.id, u.first_name, u.surname, u.prefix, u.sex, u.public,
                   CASE WHEN u.nick = '' THEN ARRAY[]::TEXT[] ELSE string_to_array(u.nick, chr(31)) END,
                   u.notes, $9
            FROM UNNEST($1::uuid[], $2::text[], $3::text[], $4::text[], $5::text[], $6::bool[], $7::text[], $8::text[])
                 AS u(id, first_name, surname, prefix, sex, public, nick, notes)
            "#,
        )
        .bind(&ids)
        .bind(&first)
        .bind(&surname)
        .bind(&prefix)
        .bind(&sex)
        .bind(&public)
        .bind(&nicknames)
        .bind(&notes)
        .bind(by.map(|w| w.0))
        .execute(&mut *tx)
        .await?;
    }
    report.persons = batch.persons.len();
    report.private_persons = batch.persons.iter().filter(|p| p.private == Some(true)).count();

    // Familles et enfants.
    let family_ids: HashMap<&str, Uuid> = batch
        .families
        .iter()
        .map(|f| (f.key.as_str(), Uuid::new_v4()))
        .collect();
    let pid = |k: &Option<String>| k.as_deref().and_then(|k| person_ids.get(k)).copied();
    for chunk in batch.families.chunks(CHUNK) {
        let ids: Vec<Uuid> = chunk.iter().map(|f| family_ids[f.key.as_str()]).collect();
        let fathers: Vec<Option<Uuid>> = chunk.iter().map(|f| pid(&f.father)).collect();
        let mothers: Vec<Option<Uuid>> = chunk.iter().map(|f| pid(&f.mother)).collect();
        let notes: Vec<Option<String>> = chunk.iter().map(|f| f.notes.clone()).collect();
        let public: Vec<bool> = chunk.iter().map(|f| f.private != Some(true)).collect();
        sqlx::query(
            r#"
            INSERT INTO families (id, father_id, mother_id, notes, public)
            SELECT * FROM UNNEST($1::uuid[], $2::uuid[], $3::uuid[], $4::text[], $5::bool[])
            "#,
        )
        .bind(&ids)
        .bind(&fathers)
        .bind(&mothers)
        .bind(&notes)
        .bind(&public)
        .execute(&mut *tx)
        .await?;
    }
    let mut children: Vec<(Uuid, Uuid, i32)> = Vec::new();
    for f in &batch.families {
        let fid = family_ids[f.key.as_str()];
        for (i, c) in f.children.iter().enumerate() {
            if let Some(cid) = person_ids.get(c.as_str()) {
                children.push((fid, *cid, i as i32));
            }
        }
    }
    for chunk in children.chunks(CHUNK) {
        let (f, c, o): (Vec<Uuid>, Vec<Uuid>, Vec<i32>) = chunk.iter().fold(
            (Vec::new(), Vec::new(), Vec::new()),
            |(mut f, mut c, mut o), (a, b, d)| {
                f.push(*a);
                c.push(*b);
                o.push(*d);
                (f, c, o)
            },
        );
        sqlx::query(
            "INSERT INTO family_children (family_id, child_id, child_order)
             SELECT * FROM UNNEST($1::uuid[], $2::uuid[], $3::int[])",
        )
        .bind(&f)
        .bind(&c)
        .bind(&o)
        .execute(&mut *tx)
        .await?;
    }
    report.families = batch.families.len();

    // Événements, lieux, sources.
    let mut events: Vec<EventRow> = Vec::new();
    for p in &batch.persons {
        let owner = EventOwner::Person(PersonId(person_ids[p.key.as_str()]));
        for (kind, e) in [(EventKind::Birth, &p.birth), (EventKind::Death, &p.death)] {
            if let Some(event) = e {
                events.push(EventRow { id: Uuid::new_v4(), owner, kind, event });
            }
        }
    }
    for f in &batch.families {
        if let Some(event) = &f.marriage {
            events.push(EventRow {
                id: Uuid::new_v4(),
                owner: EventOwner::Family(FamilyId(family_ids[f.key.as_str()])),
                kind: EventKind::Marriage,
                event,
            });
        }
    }
    let places: Vec<&PlaceRec> = events.iter().filter_map(|e| e.event.place.as_ref()).collect();
    let place_ids = resolve_places(&mut tx, &places, &mut report).await?;

    for chunk in events.chunks(CHUNK) {
        let mut ids = Vec::new();
        let mut persons = Vec::new();
        let mut families = Vec::new();
        let mut kinds = Vec::new();
        let mut qualifiers = Vec::new();
        let mut starts = Vec::new();
        let mut grains = Vec::new();
        let mut ends = Vec::new();
        let mut end_grains = Vec::new();
        let mut place = Vec::new();
        let mut notes = Vec::new();
        for row in chunk {
            ids.push(row.id);
            match row.owner {
                EventOwner::Person(p) => {
                    persons.push(Some(p.0));
                    families.push(None);
                }
                EventOwner::Family(f) => {
                    persons.push(None);
                    families.push(Some(f.0));
                }
            }
            kinds.push(row.kind.as_str());
            let stored = row.event.date.as_ref().map(GenealogicalDate::to_storage);
            qualifiers.push(stored.as_ref().map_or("unknown", |s| s.qualifier));
            starts.push(stored.as_ref().map(|s| s.start));
            grains.push(stored.as_ref().map(|s| s.granularity));
            ends.push(stored.as_ref().and_then(|s| s.end));
            end_grains.push(stored.as_ref().and_then(|s| s.end_granularity));
            place.push(row.event.place.as_ref().map(|p| place_ids[&p.name.to_lowercase()]));
            notes.push(row.event.notes.clone());
        }
        sqlx::query(
            r#"
            INSERT INTO events (id, person_id, family_id, event_type, date_type, date_value,
                                date_granularity, date_value_end, date_end_granularity, place_id, notes, updated_by)
            SELECT u.*, $12 FROM UNNEST($1::uuid[], $2::uuid[], $3::uuid[], $4::text[], $5::text[], $6::date[],
                                        $7::text[], $8::date[], $9::text[], $10::uuid[], $11::text[]) AS u
            "#,
        )
        .bind(&ids)
        .bind(&persons)
        .bind(&families)
        .bind(&kinds)
        .bind(&qualifiers)
        .bind(&starts)
        .bind(&grains)
        .bind(&ends)
        .bind(&end_grains)
        .bind(&place)
        .bind(&notes)
        .bind(by.map(|w| w.0))
        .execute(&mut *tx)
        .await?;
    }
    report.events = events.len();

    let sources: Vec<(Uuid, Uuid, i32, &SourceRec)> = events
        .iter()
        .flat_map(|row| {
            row.event
                .sources
                .iter()
                .enumerate()
                .map(move |(i, s)| (Uuid::new_v4(), row.id, i as i32, s))
        })
        .collect();
    for chunk in sources.chunks(CHUNK) {
        let ids: Vec<Uuid> = chunk.iter().map(|s| s.0).collect();
        let titles: Vec<String> = chunk.iter().map(|s| s.3.title.chars().take(500).collect()).collect();
        let authors: Vec<Option<String>> = chunk.iter().map(|s| s.3.author.clone()).collect();
        let pubs: Vec<Option<String>> = chunk.iter().map(|s| s.3.publication_info.clone()).collect();
        let repos: Vec<Option<String>> = chunk.iter().map(|s| s.3.repository.clone()).collect();
        let notes: Vec<Option<String>> = chunk.iter().map(|s| s.3.notes.clone()).collect();
        sqlx::query(
            "INSERT INTO sources (id, title, author, publication_info, repository, notes)
             SELECT * FROM UNNEST($1::uuid[], $2::text[], $3::text[], $4::text[], $5::text[], $6::text[])",
        )
        .bind(&ids)
        .bind(&titles)
        .bind(&authors)
        .bind(&pubs)
        .bind(&repos)
        .bind(&notes)
        .execute(&mut *tx)
        .await?;
        let event_ids: Vec<Uuid> = chunk.iter().map(|s| s.1).collect();
        let positions: Vec<i32> = chunk.iter().map(|s| s.2).collect();
        sqlx::query(
            "INSERT INTO event_sources (event_id, source_id, position)
             SELECT * FROM UNNEST($1::uuid[], $2::uuid[], $3::int[])",
        )
        .bind(&event_ids)
        .bind(&ids)
        .bind(&positions)
        .execute(&mut *tx)
        .await?;
    }
    report.sources = sources.len();

    if dry_run {
        tx.rollback().await?;
    } else {
        tx.commit().await?;
    }
    Ok(report)
}

fn parse_sex(value: &str) -> Sex {
    match value {
        "Male" => Sex::Male,
        "Female" => Sex::Female,
        _ => Sex::Unknown,
    }
}

/// Exporte la base vers un lot. Sans `include_private`, seules les fiches
/// et familles publiques sont exportées (les références vers des fiches
/// privées sont retirées).
pub async fn export_batch(pool: &PgPool, include_private: bool) -> Result<Batch> {
    let mut batch = Batch::default();
    let rows = sqlx::query(
        "SELECT id, first_name, surname, surname_prefix, sex, public, nicknames, notes
         FROM persons WHERE public OR $1 ORDER BY surname, first_name, id",
    )
    .bind(include_private)
    .fetch_all(pool)
    .await?;
    let mut ids: Vec<PersonId> = Vec::new();
    let mut index: HashMap<Uuid, usize> = HashMap::new();
    for row in &rows {
        let id: Uuid = row.get("id");
        let mut p = PersonRec::new(id.to_string());
        p.first_name = row.get("first_name");
        p.surname = row.get("surname");
        p.surname_prefix = row.get("surname_prefix");
        p.sex = parse_sex(row.get::<String, _>("sex").as_str());
        p.nicknames = row.get::<Option<Vec<String>>, _>("nicknames").unwrap_or_default();
        p.notes = row.get("notes");
        p.private = (!row.get::<bool, _>("public")).then_some(true);
        index.insert(id, batch.persons.len());
        ids.push(PersonId(id));
        batch.persons.push(p);
    }

    let to_rec = |e: crate::events::EventRecord| EventRec {
        date: e.date,
        place: e.place.map(|p| PlaceRec {
            name: p.name,
            latitude: p.coordinates.map(|c| c.latitude()),
            longitude: p.coordinates.map(|c| c.longitude()),
        }),
        notes: e.notes,
        sources: e
            .sources
            .into_iter()
            .map(|s| SourceRec {
                title: s.title,
                author: s.author,
                publication_info: s.publication_info,
                repository: s.repository,
                notes: s.notes,
            })
            .collect(),
    };
    let events = EventRepository::new(pool.clone());
    for chunk in ids.chunks(CHUNK) {
        for e in events.for_persons(chunk, &[EventKind::Birth, EventKind::Death]).await? {
            if let EventOwner::Person(p) = e.owner {
                let person = &mut batch.persons[index[&p.0]];
                match e.kind {
                    EventKind::Birth => person.birth = Some(to_rec(e)),
                    EventKind::Death => person.death = Some(to_rec(e)),
                    EventKind::Marriage => {}
                }
            }
        }
    }

    let family_rows = sqlx::query(
        "SELECT f.id, f.father_id, f.mother_id, f.notes, f.public,
                COALESCE(array_agg(fc.child_id ORDER BY fc.child_order) FILTER (WHERE fc.child_id IS NOT NULL), '{}') AS children
         FROM families f LEFT JOIN family_children fc ON fc.family_id = f.id
         WHERE f.public OR $1
         GROUP BY f.id ORDER BY f.created_at, f.id",
    )
    .bind(include_private)
    .fetch_all(pool)
    .await?;
    let known = |id: Option<Uuid>| id.filter(|i| index.contains_key(i)).map(|i| i.to_string());
    let mut family_index: HashMap<Uuid, usize> = HashMap::new();
    let mut family_ids = Vec::new();
    for row in &family_rows {
        let id: Uuid = row.get("id");
        let children: Vec<Uuid> = row.get("children");
        let family = FamilyRec {
            key: id.to_string(),
            father: known(row.get("father_id")),
            mother: known(row.get("mother_id")),
            children: children.into_iter().filter_map(|c| known(Some(c))).collect(),
            marriage: None,
            notes: row.get("notes"),
            private: (!row.get::<bool, _>("public")).then_some(true),
        };
        if family.father.is_none() && family.mother.is_none() && family.children.is_empty() {
            continue;
        }
        family_index.insert(id, batch.families.len());
        family_ids.push(FamilyId(id));
        batch.families.push(family);
    }
    for chunk in family_ids.chunks(CHUNK) {
        for e in events.for_families(chunk, &[EventKind::Marriage]).await? {
            if let EventOwner::Family(f) = e.owner {
                batch.families[family_index[&f.0]].marriage = Some(to_rec(e));
            }
        }
    }
    Ok(batch)
}
