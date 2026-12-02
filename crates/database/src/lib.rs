use std::collections::HashMap;

use anyhow::{anyhow, Result};
use genealogy_types::{Family, FamilyId, Person, PersonId, Sex, WizardId};
use neo4rs::{query, Graph};
use redis::{aio::ConnectionManager, AsyncCommands};
use serde_json::json;
use sqlx::{postgres::PgPoolOptions, PgPool, Row, Transaction, QueryBuilder, Postgres};
use chrono::{NaiveDate, NaiveDateTime};
use uuid::Uuid;

pub mod auth_store;
pub mod events;
pub mod places;

pub use auth_store::{RateCounter, SessionStore, WizardRecord, WizardRepository};
pub use places::{
    Coordinates, CoordinatesSource, PlaceDraft, PlaceEvent, PlaceIndexEntry, PlaceRecord, PlaceRef,
    PlaceRepository, PlaceUsage,
};
pub use events::{
    EventDraft, EventKind, EventOwner, EventRecord, EventRepository, SourceDraft, SourceRecord,
};

type PgTx<'a> = Transaction<'a, Postgres>;

/// Pools partagés pour l'ensemble de l'application.
#[derive(Clone)]
pub struct DatabasePool {
    pub postgres: PgPool,
    pub neo4j: Graph,
    pub redis: ConnectionManager,
}

impl DatabasePool {
    pub async fn new(postgres_url: &str, neo4j_url: &str, redis_url: &str) -> Result<Self> {
        let postgres = PgPoolOptions::new()
            .max_connections(50)
            .connect(postgres_url)
            .await?;

        let neo4j = Graph::new(neo4j_url, "", "").await?;

        let redis_client = redis::Client::open(redis_url)?;
        let redis = ConnectionManager::new(redis_client).await?;

        Ok(Self {
            postgres,
            neo4j,
            redis,
        })
    }
}

/// Repository centré sur les personnes.
pub struct PersonRepository {
    pub pool: DatabasePool,
}

pub struct PersonUpdate {
    pub first_name: Option<String>,
    pub surname: Option<String>,
    pub surname_prefix: Option<Option<String>>,
    pub sex: Option<Sex>,
    pub notes: Option<Option<String>>,
    pub public: Option<bool>,
    pub updated_by: Option<WizardId>,
}

impl PersonUpdate {
    fn has_changes(&self) -> bool {
        self.first_name.is_some()
            || self.surname.is_some()
            || self.surname_prefix.is_some()
            || self.sex.is_some()
            || self.notes.is_some()
            || self.public.is_some()
            || self.updated_by.is_some()
    }
}

impl PersonRepository {
    pub fn new(pool: DatabasePool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, person: &Person) -> Result<PersonId> {
        let mut tx = self.pool.postgres.begin().await?;

        sqlx::query(
            r#"
            INSERT INTO persons (id, first_name, surname, surname_prefix, sex, public, notes, updated_by)
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            "#,
        )
        .bind(person.id.0)
        .bind(&person.first_name)
        .bind(&person.surname)
        .bind(&person.surname_prefix)
        .bind(format!("{:?}", person.sex))
        .bind(person.public)
        .bind(&person.notes)
        .bind(person.updated_by.map(|w| w.0))
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        self.create_neo4j_node(&person.id).await?;
        self.invalidate_cache(&person.id).await?;

        Ok(person.id)
    }

    pub async fn find_by_id(&self, id: PersonId) -> Result<Option<Person>> {
        if let Some(person) = self.get_from_cache(&id).await? {
            return Ok(Some(person));
        }

        let row = sqlx::query(
            r#"
            SELECT id, first_name, surname, surname_prefix, sex, public, notes,
                   created_at, updated_at, updated_by
            FROM persons
            WHERE id = $1
            "#,
        )
        .bind(id.0)
        .fetch_optional(&self.pool.postgres)
        .await?;

        let person = row.map(|r| row_to_person(&r));

        if let Some(ref p) = person {
            self.set_cache(p).await?;
        }

        Ok(person)
    }

    /// Charge plusieurs personnes en une requête (sans passer par le cache).
    /// L'ordre du résultat n'est pas garanti.
    pub async fn find_many(&self, ids: &[PersonId]) -> Result<Vec<Person>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let uuids: Vec<Uuid> = ids.iter().map(|id| id.0).collect();
        let rows = sqlx::query(
            r#"
            SELECT id, first_name, surname, surname_prefix, sex, public, notes,
                   created_at, updated_at, updated_by
            FROM persons
            WHERE id = ANY($1)
            "#,
        )
        .bind(&uuids)
        .fetch_all(&self.pool.postgres)
        .await?;
        Ok(rows.iter().map(row_to_person).collect())
    }

    /// Recherche par nom (50 résultats au plus). Les fiches privées ne sont
    /// renvoyées que si `include_private` est vrai : le filtre est appliqué
    /// dans la requête, pas après coup.
    pub async fn search_by_name(
        &self,
        surname: &str,
        first_name: &str,
        include_private: bool,
    ) -> Result<Vec<Person>> {
        let rows = sqlx::query(
            r#"
            SELECT id, first_name, surname, surname_prefix, sex, public, notes,
                   created_at, updated_at, updated_by
            FROM persons
            WHERE surname ILIKE $1 ESCAPE '\'
              AND first_name ILIKE $2 ESCAPE '\'
              AND (public OR $3)
            ORDER BY surname, first_name
            LIMIT 50
            "#,
        )
        // Nom et prénom sont cherchés séparément : « Mart » trouve
        // « Martin » (l'ancien motif « %nom prénom% » exigeait le nom
        // complet suivi d'un espace).
        .bind(format!("%{}%", escape_like(surname.trim())))
        .bind(format!("%{}%", escape_like(first_name.trim())))
        .bind(include_private)
        .fetch_all(&self.pool.postgres)
        .await?;

        Ok(rows.iter().map(row_to_person).collect())
    }

    pub async fn update(&self, id: PersonId, updates: PersonUpdate) -> Result<Option<Person>> {
        if !updates.has_changes() {
            return self.find_by_id(id).await;
        }

        let existing = self.find_by_id(id).await?;
        if existing.is_none() {
            return Ok(None);
        }
        let previous_public = existing.as_ref().map(|p| p.public).unwrap_or(true);

        let public = updates.public;
        let updated_by = updates.updated_by;
        let mut builder = person_update_query(id, &updates);

        let row = builder
            .build()
            .fetch_optional(&self.pool.postgres)
            .await?;

        let person = row.map(|r| row_to_person(&r));

        if let Some(ref updated) = person {
            if let Some(new_public) = public {
                if new_public != previous_public {
                    self.log_privacy_change(&id, updated_by, previous_public, new_public)
                        .await?;
                }
            }
            self.set_cache(updated).await?;
        }

        Ok(person)
    }

    async fn create_neo4j_node(&self, person_id: &PersonId) -> Result<()> {
        let query = query("MERGE (:Person {id: $id})").param("id", person_id.0.to_string());
        self.pool.neo4j.run(query).await?;
        Ok(())
    }

    async fn invalidate_cache(&self, person_id: &PersonId) -> Result<()> {
        let mut conn = self.pool.redis.clone();
        let key = format!("person:{}", person_id.0);
        conn.del::<_, ()>(key).await?;
        Ok(())
    }

    async fn get_from_cache(&self, person_id: &PersonId) -> Result<Option<Person>> {
        let mut conn = self.pool.redis.clone();
        let key = format!("person:{}", person_id.0);
        let cached: Option<String> = conn.get(key).await?;
        match cached {
            Some(json) => Ok(Some(serde_json::from_str(&json)?)),
            None => Ok(None),
        }
    }

    async fn set_cache(&self, person: &Person) -> Result<()> {
        let mut conn = self.pool.redis.clone();
        let key = format!("person:{}", person.id.0);
        let json = serde_json::to_string(person)?;
        conn.set_ex::<_, _, ()>(key, json, 3600).await?;
        Ok(())
    }

    async fn log_privacy_change(
        &self,
        person_id: &PersonId,
        changed_by: Option<WizardId>,
        old_public: bool,
        new_public: bool,
    ) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO privacy_logs (id, person_id, changed_by, old_public, new_public)
            VALUES ($1, $2, $3, $4, $5)
            "#,
        )
        .bind(uuid::Uuid::new_v4())
        .bind(person_id.0)
        .bind(changed_by.map(|w| w.0))
        .bind(old_public)
        .bind(new_public)
        .execute(&self.pool.postgres)
        .await?;
        Ok(())
    }
}

fn row_to_person(row: &sqlx::postgres::PgRow) -> Person {
    use chrono::NaiveDateTime;
    let created_at: NaiveDateTime = row.get("created_at");
    let updated_at: NaiveDateTime = row.get("updated_at");
    let id = row.get::<uuid::Uuid, _>("id");
    let sex_str: String = row.get("sex");

    Person {
        id: PersonId(id),
        first_name: row.get("first_name"),
        surname: row.get("surname"),
        surname_prefix: row.get::<Option<String>, _>("surname_prefix"),
        nicknames: Vec::new(),
        sex: parse_sex(&sex_str),
        birth: None,
        death: None,
        other_events: Vec::new(),
        occupation: Vec::new(),
        titles: Vec::new(),
        notes: row.get::<Option<String>, _>("notes"),
        sources: Vec::new(),
        images: Vec::new(),
        public: row.get("public"),
        created_at,
        updated_at,
        updated_by: row
            .get::<Option<Uuid>, _>("updated_by")
            .map(WizardId),
    }
}

/// Neutralise les jokers `%` et `_` saisis par l'utilisateur dans un motif
/// `ILIKE` (sinon « % » suffirait à lister toute la base).
pub(crate) fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        if matches!(c, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn parse_sex(input: &str) -> Sex {
    match input {
        "Male" | "male" | "M" => Sex::Male,
        "Female" | "female" | "F" => Sex::Female,
        _ => Sex::Unknown,
    }
}

/// Utilitaire pour générer un snapshot JSON simplifié.
pub fn person_summary(person: &Person) -> serde_json::Value {
    json!({
        "id": person.id.0,
        "name": format!("{} {}", person.first_name, person.surname),
        "public": person.public,
    })
}

pub struct FamilyDraft {
    pub id: FamilyId,
    pub father_id: Option<PersonId>,
    pub mother_id: Option<PersonId>,
    pub children: Vec<PersonId>,
    pub notes: Option<String>,
    pub public: bool,
}

#[derive(Default)]
pub struct FamilyChanges {
    pub father_id: Option<Option<PersonId>>,
    pub mother_id: Option<Option<PersonId>>,
    pub children: Option<Vec<PersonId>>,
    pub notes: Option<Option<String>>,
    pub public: Option<bool>,
}

impl FamilyChanges {
    fn has_changes(&self) -> bool {
        self.father_id.is_some()
            || self.mother_id.is_some()
            || self.children.is_some()
            || self.notes.is_some()
            || self.public.is_some()
    }
}

pub struct FamilyEventNew {
    pub family_id: FamilyId,
    pub event_type: String,
    pub date: Option<NaiveDate>,
    pub notes: Option<String>,
}

pub struct FamilyEventRecord {
    pub id: Uuid,
    pub family_id: FamilyId,
    pub event_type: String,
    pub date: Option<NaiveDate>,
    pub notes: Option<String>,
}

pub struct FamilyRepository {
    pub pool: DatabasePool,
}

impl FamilyRepository {
    pub fn new(pool: DatabasePool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, draft: FamilyDraft) -> Result<Family> {
        let mut tx = self.pool.postgres.begin().await?;

        sqlx::query(
            r#"
            INSERT INTO families (id, father_id, mother_id, notes, public)
            VALUES ($1, $2, $3, $4, $5)
            "#,
        )
        .bind(draft.id.0)
        .bind(draft.father_id.map(|id| id.0))
        .bind(draft.mother_id.map(|id| id.0))
        .bind(draft.notes.as_deref())
        .bind(draft.public)
        .execute(&mut *tx)
        .await?;

        self.replace_children(&mut tx, draft.id, &draft.children).await?;

        tx.commit().await?;

        self.sync_children_edges(&draft.children).await?;

        self.find_by_id(draft.id)
            .await?
            .ok_or_else(|| anyhow!("Family not found after creation"))
    }

    pub async fn update(&self, id: FamilyId, changes: FamilyChanges) -> Result<Option<Family>> {
        if !changes.has_changes() {
            return self.find_by_id(id).await;
        }

        let FamilyChanges {
            father_id,
            mother_id,
            children,
            notes,
            public,
        } = changes;

        let father_field = father_id;
        let mother_field = mother_id;
        let notes_field = notes;
        let public_field = public;

        let Some(existing) = self.find_by_id(id).await? else {
            return Ok(None);
        };
        let parents_changed = father_field.is_some() || mother_field.is_some();
        let to_resync = children_to_resync(
            &existing.children,
            children.as_deref(),
            parents_changed,
        );

        let mut tx = self.pool.postgres.begin().await?;

        if let Some(mut builder) = family_update_query(
            id,
            &father_field,
            &mother_field,
            &notes_field,
            public_field,
        ) {
            builder.build().execute(&mut *tx).await?;
        }

        if let Some(children) = children {
            self.replace_children(&mut tx, id, &children).await?;
        }

        // Neo4j n'est écrit qu'une fois PostgreSQL validé.
        tx.commit().await?;

        self.sync_children_edges(&to_resync).await?;

        self.find_by_id(id).await
    }

    pub async fn append_child(&self, id: FamilyId, child: PersonId) -> Result<Family> {
        let family = self
            .find_by_id(id)
            .await?
            .ok_or_else(|| anyhow!("Family not found"))?;
        let mut children = family.children;
        if !children.iter().any(|c| c.0 == child.0) {
            children.push(child);
        }
        self.update(
            id,
            FamilyChanges {
                children: Some(children),
                ..Default::default()
            },
        )
        .await?
        .ok_or_else(|| anyhow!("Family not found after update"))
    }

    pub async fn remove_child(&self, id: FamilyId, child: PersonId) -> Result<Family> {
        let family = self
            .find_by_id(id)
            .await?
            .ok_or_else(|| anyhow!("Family not found"))?;
        let children: Vec<PersonId> = family
            .children
            .into_iter()
            .filter(|c| c.0 != child.0)
            .collect();
        self.update(
            id,
            FamilyChanges {
                children: Some(children),
                ..Default::default()
            },
        )
        .await?
        .ok_or_else(|| anyhow!("Family not found after update"))
    }

    pub async fn set_privacy(&self, id: FamilyId, public: bool) -> Result<Family> {
        self.update(
            id,
            FamilyChanges {
                public: Some(public),
                ..Default::default()
            },
        )
        .await?
        .ok_or_else(|| anyhow!("Family not found after update"))
    }

    pub async fn add_event(&self, event: FamilyEventNew) -> Result<FamilyEventRecord> {
        let date_type = if event.date.is_some() { "exact" } else { "unknown" };
        let row = sqlx::query(
            r#"
            INSERT INTO events (id, family_id, event_type, date_type, date_value, person_id, notes)
            VALUES ($1, $2, $3, $4, $5, NULL, $6)
            RETURNING id, family_id, event_type, date_value, notes
            "#,
        )
        .bind(Uuid::new_v4())
        .bind(event.family_id.0)
        .bind(&event.event_type)
        .bind(date_type)
        .bind(event.date)
        .bind(event.notes.as_deref())
        .fetch_one(&self.pool.postgres)
        .await?;

        Ok(FamilyEventRecord {
            id: row.get::<Uuid, _>("id"),
            family_id: FamilyId(row.get::<Uuid, _>("family_id")),
            event_type: row.get("event_type"),
            date: row.get::<Option<NaiveDate>, _>("date_value"),
            notes: row.get::<Option<String>, _>("notes"),
        })
    }

    /// Père et mère de chaque enfant demandé, d'après la première famille
    /// où il figure comme enfant (une requête pour tous les enfants).
    pub async fn parents_of_many(
        &self,
        children: &[PersonId],
    ) -> Result<HashMap<PersonId, (Option<PersonId>, Option<PersonId>)>> {
        if children.is_empty() {
            return Ok(HashMap::new());
        }
        let uuids: Vec<Uuid> = children.iter().map(|id| id.0).collect();
        let rows = sqlx::query(
            r#"
            SELECT DISTINCT ON (fc.child_id) fc.child_id, f.father_id, f.mother_id
            FROM family_children fc
            JOIN families f ON f.id = fc.family_id
            WHERE fc.child_id = ANY($1)
            ORDER BY fc.child_id, f.created_at
            "#,
        )
        .bind(&uuids)
        .fetch_all(&self.pool.postgres)
        .await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                (
                    PersonId(row.get::<Uuid, _>("child_id")),
                    (
                        row.get::<Option<Uuid>, _>("father_id").map(PersonId),
                        row.get::<Option<Uuid>, _>("mother_id").map(PersonId),
                    ),
                )
            })
            .collect())
    }

    /// Familles où la personne figure comme enfant.
    pub async fn families_as_child(&self, person: PersonId) -> Result<Vec<Family>> {
        self.families_where(
            "id IN (SELECT family_id FROM family_children WHERE child_id = $1)",
            person,
        )
        .await
    }

    /// Familles où la personne est le père ou la mère (ses unions).
    pub async fn families_as_parent(&self, person: PersonId) -> Result<Vec<Family>> {
        self.families_where("father_id = $1 OR mother_id = $1", person)
            .await
    }

    async fn families_where(&self, condition: &'static str, person: PersonId) -> Result<Vec<Family>> {
        let rows = sqlx::query(&format!(
            "SELECT id, father_id, mother_id, notes, public, created_at, updated_at
             FROM families WHERE {condition} ORDER BY created_at"
        ))
        .bind(person.0)
        .fetch_all(&self.pool.postgres)
        .await?;
        let mut families = Vec::with_capacity(rows.len());
        for row in rows {
            let id = FamilyId(row.get::<Uuid, _>("id"));
            let children = self.fetch_children(id).await?;
            families.push(row_to_family(&row, children));
        }
        Ok(families)
    }

    pub async fn find_by_id(&self, id: FamilyId) -> Result<Option<Family>> {
        let row = sqlx::query(
            r#"
            SELECT id, father_id, mother_id, notes, public, created_at, updated_at
            FROM families
            WHERE id = $1
            "#,
        )
        .bind(id.0)
        .fetch_optional(&self.pool.postgres)
        .await?;

        if let Some(row) = row {
            let children = self.fetch_children(id).await?;
            Ok(Some(row_to_family(&row, children)))
        } else {
            Ok(None)
        }
    }

    async fn replace_children(
        &self,
        tx: &mut PgTx<'_>,
        family_id: FamilyId,
        children: &[PersonId],
    ) -> Result<()> {
        sqlx::query("DELETE FROM family_children WHERE family_id = $1")
            .bind(family_id.0)
            .execute(&mut **tx)
            .await?;

        for (order, child) in children.iter().enumerate() {
            sqlx::query(
                r#"
                INSERT INTO family_children (family_id, child_id, child_order)
                VALUES ($1, $2, $3)
                "#,
            )
            .bind(family_id.0)
            .bind(child.0)
            .bind(order as i32)
            .execute(&mut **tx)
            .await?;
        }
        Ok(())
    }

    /// Resynchronise dans Neo4j les liens `CHILD_OF` des enfants donnés à
    /// partir de PostgreSQL (source de vérité) : crée les liens manquants et
    /// supprime ceux qu'aucune famille ne justifie plus (enfant retiré,
    /// parent remplacé ou effacé).
    async fn sync_children_edges(&self, children: &[PersonId]) -> Result<()> {
        for child in children {
            let parents = self.parents_in_postgres(*child).await?;
            sync_child_parent_edges(&self.pool.neo4j, *child, &parents).await?;
        }
        Ok(())
    }

    /// Parents d'une personne d'après toutes les familles où elle figure
    /// comme enfant.
    async fn parents_in_postgres(&self, child: PersonId) -> Result<Vec<PersonId>> {
        let rows = sqlx::query(
            r#"
            SELECT DISTINCT p.parent_id
            FROM family_children fc
            JOIN families f ON f.id = fc.family_id
            CROSS JOIN LATERAL (VALUES (f.father_id), (f.mother_id)) AS p(parent_id)
            WHERE fc.child_id = $1 AND p.parent_id IS NOT NULL
            "#,
        )
        .bind(child.0)
        .fetch_all(&self.pool.postgres)
        .await?;

        Ok(rows
            .into_iter()
            .map(|row| PersonId(row.get::<Uuid, _>("parent_id")))
            .collect())
    }

    async fn fetch_children(&self, family_id: FamilyId) -> Result<Vec<PersonId>> {
        let rows = sqlx::query(
            r#"
            SELECT child_id
            FROM family_children
            WHERE family_id = $1
            ORDER BY child_order
            "#,
        )
        .bind(family_id.0)
        .fetch_all(&self.pool.postgres)
        .await?;

        Ok(rows
            .into_iter()
            .map(|row| PersonId(row.get::<Uuid, _>("child_id")))
            .collect())
    }
}

/// Requête `UPDATE persons` pour les seuls champs fournis.
///
/// Les valeurs sont ajoutées sans séparateur (`push_bind_unseparated`) :
/// `Separated::push` insère « , » avant chaque élément, ce qui produisait
/// auparavant `first_name = , $1` et faisait échouer toute mise à jour.
fn person_update_query(id: PersonId, u: &PersonUpdate) -> QueryBuilder<'static, Postgres> {
    let mut builder = QueryBuilder::<Postgres>::new("UPDATE persons SET ");
    let mut separated = builder.separated(", ");

    if let Some(value) = &u.first_name {
        separated.push("first_name = ");
        separated.push_bind_unseparated(value.clone());
    }
    if let Some(value) = &u.surname {
        separated.push("surname = ");
        separated.push_bind_unseparated(value.clone());
    }
    if let Some(prefix_option) = &u.surname_prefix {
        separated.push("surname_prefix = ");
        match prefix_option {
            Some(prefix) => separated.push_bind_unseparated(prefix.clone()),
            None => separated.push_unseparated("NULL"),
        };
    }
    if let Some(sex) = u.sex {
        separated.push("sex = ");
        separated.push_bind_unseparated(format!("{:?}", sex));
    }
    if let Some(notes_option) = &u.notes {
        separated.push("notes = ");
        match notes_option {
            Some(notes) => separated.push_bind_unseparated(notes.clone()),
            None => separated.push_unseparated("NULL"),
        };
    }
    if let Some(public) = u.public {
        separated.push("public = ");
        separated.push_bind_unseparated(public);
    }
    if let Some(wizard) = u.updated_by {
        separated.push("updated_by = ");
        separated.push_bind_unseparated(wizard.0);
    }
    separated.push("updated_at = NOW()");

    builder.push(" WHERE id = ");
    builder.push_bind(id.0);
    builder.push(
        " RETURNING id, first_name, surname, surname_prefix, sex, public, notes, created_at, updated_at, updated_by",
    );
    builder
}

/// Requête `UPDATE families` pour les seuls champs fournis, ou `None` si
/// aucune colonne de `families` ne change (cas d'une modification des seuls
/// enfants).
fn family_update_query(
    id: FamilyId,
    father: &Option<Option<PersonId>>,
    mother: &Option<Option<PersonId>>,
    notes: &Option<Option<String>>,
    public: Option<bool>,
) -> Option<QueryBuilder<'static, Postgres>> {
    if father.is_none() && mother.is_none() && notes.is_none() && public.is_none() {
        return None;
    }
    let mut builder = QueryBuilder::<Postgres>::new("UPDATE families SET ");
    let mut separated = builder.separated(", ");

    if let Some(father) = father {
        separated.push("father_id = ");
        match father {
            Some(fid) => separated.push_bind_unseparated(fid.0),
            None => separated.push_unseparated("NULL"),
        };
    }
    if let Some(mother) = mother {
        separated.push("mother_id = ");
        match mother {
            Some(mid) => separated.push_bind_unseparated(mid.0),
            None => separated.push_unseparated("NULL"),
        };
    }
    if let Some(notes) = notes {
        separated.push("notes = ");
        match notes {
            Some(text) => separated.push_bind_unseparated(text.clone()),
            None => separated.push_unseparated("NULL"),
        };
    }
    if let Some(public) = public {
        separated.push("public = ");
        separated.push_bind_unseparated(public);
    }
    separated.push("updated_at = NOW()");

    builder.push(" WHERE id = ");
    builder.push_bind(id.0);
    Some(builder)
}

/// Enfants dont les liens de parenté doivent être resynchronisés après une
/// modification de famille : anciens et nouveaux enfants si la liste change
/// (un enfant retiré doit perdre ses liens), tous les enfants actuels si un
/// parent change. Sans doublon, dans l'ordre de première apparition.
fn children_to_resync(
    existing: &[PersonId],
    new_children: Option<&[PersonId]>,
    parents_changed: bool,
) -> Vec<PersonId> {
    let mut result: Vec<PersonId> = Vec::new();
    let mut push_all = |ids: &[PersonId]| {
        for id in ids {
            if !result.contains(id) {
                result.push(*id);
            }
        }
    };
    if new_children.is_some() || parents_changed {
        push_all(existing);
    }
    if let Some(new_children) = new_children {
        push_all(new_children);
    }
    result
}

/// Aligne les liens `CHILD_OF` sortants de `child` sur la liste `parents` :
/// supprime les liens vers d'autres personnes, crée ceux qui manquent.
pub async fn sync_child_parent_edges(
    graph: &Graph,
    child: PersonId,
    parents: &[PersonId],
) -> Result<()> {
    let parent_ids: Vec<String> = parents.iter().map(|p| p.0.to_string()).collect();
    graph
        .run(
            query(
                "MATCH (c:Person {id: $child})-[r:CHILD_OF]->(p:Person)
                 WHERE NOT p.id IN $parents
                 DELETE r",
            )
            .param("child", child.0.to_string())
            .param("parents", parent_ids.clone()),
        )
        .await?;
    graph
        .run(
            query(
                "UNWIND $parents AS pid
                 MATCH (c:Person {id: $child}), (p:Person {id: pid})
                 MERGE (c)-[:CHILD_OF]->(p)",
            )
            .param("child", child.0.to_string())
            .param("parents", parent_ids),
        )
        .await?;
    Ok(())
}

fn row_to_family(row: &sqlx::postgres::PgRow, children: Vec<PersonId>) -> Family {
    let created_at: NaiveDateTime = row.get("created_at");
    let updated_at: NaiveDateTime = row.get("updated_at");
    Family {
        id: FamilyId(row.get::<Uuid, _>("id")),
        father: row.get::<Option<Uuid>, _>("father_id").map(PersonId),
        mother: row.get::<Option<Uuid>, _>("mother_id").map(PersonId),
        children,
        marriage: None,
        divorce: None,
        other_events: Vec::new(),
        notes: row.get::<Option<String>, _>("notes"),
        sources: Vec::new(),
        public: row.get("public"),
        created_at,
        updated_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: usize) -> Vec<PersonId> {
        (0..n).map(|_| PersonId(Uuid::new_v4())).collect()
    }

    #[test]
    fn rien_a_resynchroniser_si_seules_les_notes_changent() {
        let existing = ids(2);
        assert!(children_to_resync(&existing, None, false).is_empty());
    }

    /// `addFamilyChild` : anciens enfants + nouvel enfant.
    #[test]
    fn ajout_d_enfant() {
        let existing = ids(2);
        let mut new = existing.clone();
        let added = PersonId(Uuid::new_v4());
        new.push(added);
        assert_eq!(
            children_to_resync(&existing, Some(&new), false),
            vec![existing[0], existing[1], added]
        );
    }

    /// `removeFamilyChild` : l'enfant retiré doit être resynchronisé pour
    /// perdre ses liens vers les parents de la famille.
    #[test]
    fn retrait_d_enfant() {
        let existing = ids(3);
        let new = vec![existing[0], existing[2]];
        let resync = children_to_resync(&existing, Some(&new), false);
        assert!(resync.contains(&existing[1]));
        assert_eq!(resync.len(), 3);
    }

    /// Changement de parent : tous les enfants actuels sont concernés.
    #[test]
    fn changement_de_parent() {
        let existing = ids(2);
        assert_eq!(children_to_resync(&existing, None, true), existing);
    }
    fn no_person_changes() -> PersonUpdate {
        PersonUpdate {
            first_name: None,
            surname: None,
            surname_prefix: None,
            sex: None,
            notes: None,
            public: None,
            updated_by: None,
        }
    }

    #[test]
    fn requete_de_confidentialite_bien_formee() {
        let id = PersonId(Uuid::new_v4());
        let update = PersonUpdate {
            public: Some(false),
            ..no_person_changes()
        };
        let builder = person_update_query(id, &update);
        assert_eq!(
            builder.sql(),
            "UPDATE persons SET public = $1, updated_at = NOW() WHERE id = $2 RETURNING id, first_name, surname, surname_prefix, sex, public, notes, created_at, updated_at, updated_by"
        );
    }

    #[test]
    fn requete_personne_plusieurs_champs_et_null() {
        let id = PersonId(Uuid::new_v4());
        let update = PersonUpdate {
            first_name: Some("Jean".into()),
            surname_prefix: Some(None),
            sex: Some(Sex::Male),
            ..no_person_changes()
        };
        let builder = person_update_query(id, &update);
        assert!(builder.sql().starts_with(
            "UPDATE persons SET first_name = $1, surname_prefix = NULL, sex = $2, updated_at = NOW() WHERE id = $3"
        ), "{}", builder.sql());
    }

    #[test]
    fn requete_famille_changement_de_pere_et_mere_effacee() {
        let id = FamilyId(Uuid::new_v4());
        let father = Some(Some(PersonId(Uuid::new_v4())));
        let builder =
            family_update_query(id, &father, &Some(None), &None, Some(true)).unwrap();
        assert_eq!(
            builder.sql(),
            "UPDATE families SET father_id = $1, mother_id = NULL, public = $2, updated_at = NOW() WHERE id = $3"
        );
    }

    #[test]
    fn pas_de_requete_famille_si_seuls_les_enfants_changent() {
        let id = FamilyId(Uuid::new_v4());
        assert!(family_update_query(id, &None, &None, &None, None).is_none());
    }

    #[test]
    fn jokers_like_neutralises() {
        assert_eq!(escape_like("Dupont"), "Dupont");
        assert_eq!(escape_like("%"), "\\%");
        assert_eq!(escape_like("a_b\\c"), "a\\_b\\\\c");
    }
}
