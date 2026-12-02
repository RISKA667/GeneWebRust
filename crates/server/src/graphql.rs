//! Schéma GraphQL : requêtes, mutations, règles d'accès et limites de coût.
//!
//! - Lecture : un visiteur anonyme ne voit que les fiches publiques ; une
//!   fiche privée se comporte comme inexistante (`null`, absente des listes).
//! - Écriture : toute mutation exige un wizard autorisé à écrire ; l'auteur
//!   enregistré (`updated_by`) est celui de la session, jamais une valeur
//!   fournie par le client.
//! - Coût : profondeur et complexité bornées, coût élevé déclaré pour les
//!   champs qui interrogent le graphe.

use async_graphql::{
    Context, EmptySubscription, Enum, ErrorExtensions, InputObject, MaybeUndefined, Object,
    Schema, SchemaBuilder, SimpleObject, ID,
};
use auth::{AccessError, Viewer};
use chrono::{NaiveDate, Utc};
use database::{
    GraphRepository,
    DatabasePool, FamilyChanges, FamilyDraft, FamilyEventNew, FamilyEventRecord, FamilyRepository,
    PersonRepository, PersonUpdate,
};
use genealogy_core::consanguinity::{kinship_of, ConsanguinityCalculator, MAX_OPS};
use genealogy_core::relationship;
use genealogy_types::{Family, FamilyId, Person, PersonId, Sex, WizardId};
use uuid::Uuid;

use std::collections::HashMap;

use crate::config::Config;
use crate::tree::{generation_of, next_generation, push_unique, MAX_PEDIGREE_GENERATIONS};

/// Requêtes publiques : lecture des fiches et calculs, puis arbre et famille.
#[derive(async_graphql::MergedObject, Default)]
pub struct Query(QueryRoot, TreeQuery, crate::places_api::PlaceQuery);

/// Mutations : fiches et familles, puis événements datés.
#[derive(async_graphql::MergedObject, Default)]
pub struct Mutation(
    MutationRoot,
    crate::events_api::EventMutation,
    crate::places_api::PlaceMutation,
);

pub type GenealogySchema = Schema<Query, Mutation, EmptySubscription>;

/// Schéma avec ses limites, sans données : `main` y ajoute la base, les
/// tests l'utilisent tel quel.
pub fn schema_builder(config: &Config) -> SchemaBuilder<Query, Mutation, EmptySubscription> {
    Schema::build(Query::default(), Mutation::default(), EmptySubscription)
        .limit_depth(config.graphql_max_depth)
        .limit_complexity(config.graphql_max_complexity)
}

static ANONYMOUS: Viewer = Viewer::Anonymous;

/// Auteur de la requête. En l'absence d'information, anonyme.
fn viewer<'a>(ctx: &Context<'a>) -> &'a Viewer {
    ctx.data_opt::<Viewer>().unwrap_or(&ANONYMOUS)
}

fn access_error(err: AccessError) -> async_graphql::Error {
    async_graphql::Error::new(err.message()).extend_with(|_, ext| ext.set("code", err.code()))
}

/// Exige un wizard autorisé à écrire et renvoie son identifiant.
pub(crate) fn require_writer(ctx: &Context<'_>) -> async_graphql::Result<WizardId> {
    viewer(ctx).require_writer().map_err(access_error)
}

/// Charge une personne si elle est visible par l'auteur de la requête.
async fn visible_person(
    repo: &PersonRepository,
    viewer: &Viewer,
    id: PersonId,
) -> async_graphql::Result<Option<Person>> {
    Ok(repo
        .find_by_id(id)
        .await?
        .filter(|person| viewer.can_see(person.public)))
}

fn not_found() -> async_graphql::Error {
    async_graphql::Error::new("Personne introuvable")
}

/// Nombre maximal de générations accepté par la requête `ancestors`.
const MAX_ANCESTOR_GENERATIONS: u32 = 30;

/// Valide le nombre de générations demandé pour `ancestors`.
fn check_generations(generations: u32) -> Result<u32, String> {
    if !(1..=MAX_ANCESTOR_GENERATIONS).contains(&generations) {
        return Err(format!(
            "`generations` doit être compris entre 1 et {MAX_ANCESTOR_GENERATIONS} (reçu : {generations})"
        ));
    }
    Ok(generations)
}

/// Calculs lourds (consanguinité, parentés) simultanés sur tout le serveur :
/// au-delà, les demandes attendent, puis sont refusées après quelques
/// secondes.
static HEAVY_WORK: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

async fn heavy_permit() -> async_graphql::Result<tokio::sync::SemaphorePermit<'static>> {
    match tokio::time::timeout(std::time::Duration::from_secs(5), HEAVY_WORK.acquire()).await {
        Ok(Ok(permit)) => Ok(permit),
        _ => Err(async_graphql::Error::new(
            "Serveur occupé par d'autres calculs : réessayez dans un instant",
        )),
    }
}

/// Nombre de liens de parenté renvoyés au plus (implexe).
pub const MAX_RELATIONSHIP_LINKS: usize = 5;

/// « Prénom de NOM » d'une fiche.
fn display_name(person: &Person) -> String {
    [
        Some(person.first_name.as_str()),
        person.surname_prefix.as_deref(),
        Some(person.surname.as_str()),
    ]
    .into_iter()
    .flatten()
    .filter(|part| !part.is_empty())
    .collect::<Vec<_>>()
    .join(" ")
}

#[derive(Default)]
pub struct QueryRoot;

#[Object]
impl QueryRoot {
    async fn person(&self, ctx: &Context<'_>, id: ID) -> async_graphql::Result<Option<PersonPayload>> {
        let viewer = viewer(ctx);
        let repo = PersonRepository::new(ctx.data::<DatabasePool>()?.clone());
        Ok(visible_person(&repo, viewer, PersonId(parse_uuid(&id)?))
            .await?
            .map(|person| PersonPayload::for_viewer(person, viewer)))
    }

    // 50 résultats au plus ; coût par résultat modéré pour que la requête
    // du frontend (dates et lieux de naissance et de décès) passe.
    #[graphql(complexity = "10 + 20 * child_complexity")]
    async fn search_persons(
        &self,
        ctx: &Context<'_>,
        surname: String,
        first_name: String,
    ) -> async_graphql::Result<Vec<PersonPayload>> {
        let viewer = viewer(ctx);
        let repo = PersonRepository::new(ctx.data::<DatabasePool>()?.clone());
        let persons = repo
            .search_by_name(&surname, &first_name, viewer.can_read_private())
            .await?;
        Ok(persons
            .into_iter()
            .map(|person| PersonPayload::for_viewer(person, viewer))
            .collect())
    }

    /// Ascendants visibles. Une fiche privée n'est pas listée pour un
    /// visiteur anonyme, et ne bloque pas la remontée au-delà d'elle.
    #[graphql(complexity = "10 + (generations as usize).saturating_mul(5).saturating_mul(child_complexity)")]
    async fn ancestors(
        &self,
        ctx: &Context<'_>,
        person_id: ID,
        generations: u32,
    ) -> async_graphql::Result<Vec<PersonPayload>> {
        let viewer = viewer(ctx);
        let db = ctx.data::<DatabasePool>()?.clone();
        let uuid = parse_uuid(&person_id)?;
        let generations = check_generations(generations).map_err(async_graphql::Error::new)?;
        let repo = PersonRepository::new(db.clone());
        if visible_person(&repo, viewer, PersonId(uuid)).await?.is_none() {
            return Err(not_found());
        }

        // Requête récursive PostgreSQL : ascendants à distance minimale.
        let ids: Vec<PersonId> = GraphRepository::new(db.postgres.clone())
            .ancestors(PersonId(uuid), generations)
            .await?
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let mut found = visible_persons(&repo, viewer, &ids).await?;
        Ok(ids
            .iter()
            .filter_map(|id| found.remove(id))
            .map(|person| PersonPayload::for_viewer(person, viewer))
            .collect())
    }

    #[graphql(complexity = 200)]
    async fn consanguinity(&self, ctx: &Context<'_>, person_id: ID) -> async_graphql::Result<f64> {
        let viewer = viewer(ctx);
        let db = ctx.data::<DatabasePool>()?.clone();
        let id = PersonId(parse_uuid(&person_id)?);
        let repo = PersonRepository::new(db.clone());
        if visible_person(&repo, viewer, id).await?.is_none() {
            return Err(not_found());
        }
        let _permit = heavy_permit().await?;
        let mut calculator = ConsanguinityCalculator::new(db);
        Ok(calculator.calculate(id).await?)
    }

    /// Lien de parenté par le sang entre deux fiches visibles, nommé en
    /// français (« cousin germain », « arrière-grand-mère »…), avec les
    /// degrés et le coefficient de parenté. `null` sans ancêtre commun connu.
    /// Les ancêtres communs privés ne sont pas cités aux visiteurs.
    #[graphql(complexity = "100 + child_complexity")]
    async fn calculate_relationship(
        &self,
        ctx: &Context<'_>,
        person1_id: ID,
        person2_id: ID,
    ) -> async_graphql::Result<Option<RelationshipPayload>> {
        let viewer = viewer(ctx);
        let a = PersonId(parse_uuid(&person1_id)?);
        let b = PersonId(parse_uuid(&person2_id)?);
        let db = ctx.data::<DatabasePool>()?.clone();
        let repo = PersonRepository::new(db.clone());
        let Some(pa) = visible_person(&repo, viewer, a).await? else {
            return Err(not_found());
        };
        let Some(pb) = visible_person(&repo, viewer, b).await? else {
            return Err(not_found());
        };
        if a == b {
            return Ok(None);
        }

        let _permit = heavy_permit().await?;
        let ancestry = GraphRepository::new(db.postgres.clone())
            .ancestry(&[a, b])
            .await?;
        let (links, kinship) = tokio::task::spawn_blocking(move || {
            let parents: HashMap<PersonId, (Option<PersonId>, Option<PersonId>)> = ancestry
                .iter()
                .map(|(child, p)| (*child, (p.father, p.mother)))
                .collect();
            let links = relationship::find_links(a, b, &parents, MAX_RELATIONSHIP_LINKS);
            let kinship = kinship_of(&ancestry, a, b, MAX_OPS).ok();
            (links, kinship)
        })
        .await?;
        if links.is_empty() {
            return Ok(None);
        }

        let ancestor_ids: Vec<PersonId> = links.iter().flat_map(|l| l.ancestors.clone()).collect();
        let found = visible_persons(&repo, viewer, &ancestor_ids).await?;
        let (name_a, name_b) = (display_name(&pa), display_name(&pb));
        let links: Vec<RelationshipLinkPayload> = links
            .iter()
            .map(|link| {
                let label = relationship::label(link, pa.sex);
                RelationshipLinkPayload {
                    sentence: relationship::sentence(&name_a, &name_b, &label, pa.sex),
                    label,
                    generations_from_person1: link.up_from_a,
                    generations_from_person2: link.up_from_b,
                    civil_degree: link.civil_degree(),
                    canonical_degree: link.canonical_degree(),
                    half: link.half,
                    common_ancestors: link
                        .ancestors
                        .iter()
                        .filter_map(|id| found.get(id))
                        .map(|p| PersonPayload::for_viewer(p.clone(), viewer))
                        .collect(),
                }
            })
            .collect();
        let main = &links[0];
        Ok(Some(RelationshipPayload {
            person1: person1_id,
            person2: person2_id,
            degree: main.civil_degree,
            description: main.sentence.clone(),
            label: main.label.clone(),
            kinship,
            links,
        }))
    }
}

/// Charge les personnes demandées et ne garde que celles visibles.
async fn visible_persons(
    repo: &PersonRepository,
    viewer: &Viewer,
    ids: &[PersonId],
) -> async_graphql::Result<HashMap<PersonId, Person>> {
    Ok(repo
        .find_many(ids)
        .await?
        .into_iter()
        .filter(|person| viewer.can_see(person.public))
        .map(|person| (person.id, person))
        .collect())
}

/// Case d'un arbre d'ascendance.
#[derive(SimpleObject)]
struct PedigreeEntry {
    /// Numéro de Sosa : 1 pour la personne, 2 son père, 3 sa mère…
    sosa: u32,
    /// 1 pour la personne, 2 pour ses parents…
    generation: u32,
    person: PersonPayload,
}

/// Union d'une personne : conjoint et enfants.
#[derive(SimpleObject)]
struct UnionPayload {
    family_id: ID,
    /// Mariage (date, lieu, sources), s'il est renseigné.
    marriage: Option<crate::events_api::EventPayload>,
    spouse: Option<PersonPayload>,
    children: Vec<PersonPayload>,
}

/// Famille proche d'une personne.
#[derive(SimpleObject)]
struct PersonFamilyPayload {
    parents: Vec<PersonPayload>,
    unions: Vec<UnionPayload>,
    siblings: Vec<PersonPayload>,
}

#[Object]
impl TreeQuery {
    /// Arbre d'ascendance numéroté (Sosa). Une fiche invisible pour
    /// l'auteur de la requête n'apparaît pas, et l'arbre ne remonte pas
    /// au-delà d'elle.
    #[graphql(complexity = "10 + (1usize << generations.min(MAX_PEDIGREE_GENERATIONS)) * child_complexity")]
    async fn pedigree(
        &self,
        ctx: &Context<'_>,
        person_id: ID,
        generations: u32,
    ) -> async_graphql::Result<Vec<PedigreeEntry>> {
        if !(1..=MAX_PEDIGREE_GENERATIONS).contains(&generations) {
            return Err(async_graphql::Error::new(format!(
                "`generations` doit être compris entre 1 et {MAX_PEDIGREE_GENERATIONS}"
            )));
        }
        let viewer = viewer(ctx);
        let db = ctx.data::<DatabasePool>()?.clone();
        let persons = PersonRepository::new(db.clone());
        let families = FamilyRepository::new(db);
        let root_id = PersonId(parse_uuid(&person_id)?);
        let Some(root) = visible_person(&persons, viewer, root_id).await? else {
            return Err(not_found());
        };

        let mut entries = vec![PedigreeEntry {
            sosa: 1,
            generation: 1,
            person: PersonPayload::for_viewer(root, viewer),
        }];
        let mut frontier = vec![(1u32, root_id)];
        for _ in 0..generations {
            let ids: Vec<PersonId> = frontier.iter().map(|(_, id)| *id).collect();
            let parents = families.parents_of_many(&ids).await?;
            let candidates = next_generation(&frontier, &parents);
            let mut wanted = Vec::new();
            push_unique(&mut wanted, candidates.iter().map(|(_, id)| *id));
            let found = visible_persons(&persons, viewer, &wanted).await?;

            frontier = candidates
                .into_iter()
                .filter(|(_, id)| found.contains_key(id))
                .collect();
            for (sosa, id) in &frontier {
                entries.push(PedigreeEntry {
                    sosa: *sosa,
                    generation: generation_of(*sosa),
                    person: PersonPayload::for_viewer(found[id].clone(), viewer),
                });
            }
            if frontier.is_empty() {
                break;
            }
        }
        Ok(entries)
    }

    /// Parents, unions (conjoint et enfants) et frères et sœurs. Les
    /// familles et les fiches invisibles pour l'auteur de la requête sont
    /// omises.
    // Résultat de petite taille (parents, fratrie, unions d'une personne) :
    // coût modéré pour que la requête complète du frontend, dates comprises,
    // reste sous la limite.
    #[graphql(complexity = "20 + 3 * child_complexity")]
    async fn family(
        &self,
        ctx: &Context<'_>,
        person_id: ID,
    ) -> async_graphql::Result<PersonFamilyPayload> {
        let viewer = viewer(ctx);
        let db = ctx.data::<DatabasePool>()?.clone();
        let persons = PersonRepository::new(db.clone());
        let families = FamilyRepository::new(db);
        let id = PersonId(parse_uuid(&person_id)?);
        if visible_person(&persons, viewer, id).await?.is_none() {
            return Err(not_found());
        }

        let as_child: Vec<Family> = families
            .families_as_child(id)
            .await?
            .into_iter()
            .filter(|f| viewer.can_see(f.public))
            .collect();
        let as_parent: Vec<Family> = families
            .families_as_parent(id)
            .await?
            .into_iter()
            .filter(|f| viewer.can_see(f.public))
            .collect();

        let mut parent_ids = Vec::new();
        let mut sibling_ids = Vec::new();
        for family in &as_child {
            push_unique(&mut parent_ids, family.father.into_iter().chain(family.mother));
            push_unique(
                &mut sibling_ids,
                family.children.iter().copied().filter(|c| *c != id),
            );
        }
        let mut all = parent_ids.clone();
        push_unique(&mut all, sibling_ids.iter().copied());
        for family in &as_parent {
            push_unique(
                &mut all,
                family
                    .father
                    .into_iter()
                    .chain(family.mother)
                    .chain(family.children.iter().copied()),
            );
        }
        let found = visible_persons(&persons, viewer, &all).await?;
        let pick = |ids: &[PersonId]| -> Vec<PersonPayload> {
            ids.iter()
                .filter_map(|id| found.get(id))
                .map(|p| PersonPayload::for_viewer(p.clone(), viewer))
                .collect()
        };

        let family_ids: Vec<FamilyId> = as_parent.iter().map(|f| f.id).collect();
        let mut marriages = crate::events_api::marriages(ctx.data::<DatabasePool>()?, &family_ids).await?;
        let unions = as_parent
            .iter()
            .map(|family| {
                let spouse = [family.father, family.mother]
                    .into_iter()
                    .flatten()
                    .find(|p| *p != id);
                UnionPayload {
                    family_id: ID::from(family.id.0.to_string()),
                    marriage: marriages.remove(&family.id),
                    spouse: spouse.and_then(|s| pick(&[s]).into_iter().next()),
                    children: pick(&family.children),
                }
            })
            .collect();

        Ok(PersonFamilyPayload {
            parents: pick(&parent_ids),
            unions,
            siblings: pick(&sibling_ids),
        })
    }
}

#[derive(Default)]
pub struct TreeQuery;

#[derive(Default)]
pub struct MutationRoot;

#[Object]
impl MutationRoot {
    async fn create_person(
        &self,
        ctx: &Context<'_>,
        input: CreatePersonInput,
    ) -> async_graphql::Result<PersonPayload> {
        let writer = require_writer(ctx)?;
        let db = ctx.data::<DatabasePool>()?.clone();
        let repo = PersonRepository::new(db.clone());
        let now = Utc::now().naive_utc();
        let CreatePersonInput {
            first_name,
            surname,
            surname_prefix,
            nicknames,
            sex,
            notes,
        } = input;
        let updated_by = Some(writer);
        let person = Person {
            id: PersonId(Uuid::new_v4()),
            first_name,
            surname,
            surname_prefix,
            nicknames: nicknames.unwrap_or_default(),
            sex: sex.into(),
            birth: None,
            death: None,
            other_events: Vec::new(),
            occupation: Vec::new(),
            titles: Vec::new(),
            notes,
            sources: Vec::new(),
            images: Vec::new(),
            public: true,
            created_at: now,
            updated_at: now,
            updated_by,
        };

        repo.create(&person).await?;
        Ok(person.into())
    }

    async fn update_person(
        &self,
        ctx: &Context<'_>,
        id: ID,
        input: UpdatePersonInput,
    ) -> async_graphql::Result<PersonPayload> {
        let writer = require_writer(ctx)?;
        let db = ctx.data::<DatabasePool>()?.clone();
        let repo = PersonRepository::new(db);
        let UpdatePersonInput {
            first_name,
            surname,
            surname_prefix,
            sex,
            notes,
            public,
        } = input;
        let updates = PersonUpdate {
            first_name,
            surname,
            surname_prefix: surname_prefix.into(),
            sex: sex.map(Into::into),
            notes: notes.into(),
            public,
            updated_by: Some(writer),
        };

        let updated = repo
            .update(PersonId(parse_uuid(&id)?), updates)
            .await?
            .ok_or_else(|| async_graphql::Error::new("Personne introuvable"))?;

        Ok(updated.into())
    }

    async fn set_person_privacy(
        &self,
        ctx: &Context<'_>,
        id: ID,
        public: bool,
    ) -> async_graphql::Result<PersonPayload> {
        let writer = require_writer(ctx)?;
        let db = ctx.data::<DatabasePool>()?.clone();
        let repo = PersonRepository::new(db);
        let updated = repo
            .update(
                PersonId(parse_uuid(&id)?),
                PersonUpdate {
                    first_name: None,
                    surname: None,
                    surname_prefix: None,
                    sex: None,
                    notes: None,
                    public: Some(public),
                    updated_by: Some(writer),
                },
            )
            .await?
            .ok_or_else(|| async_graphql::Error::new("Personne introuvable"))?;
        Ok(updated.into())
    }

    async fn create_family(
        &self,
        ctx: &Context<'_>,
        input: CreateFamilyInput,
    ) -> async_graphql::Result<FamilyPayload> {
        let _writer = require_writer(ctx)?;
        let db = ctx.data::<DatabasePool>()?.clone();
        let repo = FamilyRepository::new(db);
        let children = ids_to_person_ids(input.child_ids)?;
        let family = repo
            .create(FamilyDraft {
                id: FamilyId(Uuid::new_v4()),
                father_id: parse_optional_person_id(input.father_id)?,
                mother_id: parse_optional_person_id(input.mother_id)?,
                children,
                notes: input.notes,
                public: input.public.unwrap_or(true),
            })
            .await?;
        Ok(family.into())
    }

    async fn update_family(
        &self,
        ctx: &Context<'_>,
        id: ID,
        input: UpdateFamilyInput,
    ) -> async_graphql::Result<FamilyPayload> {
        let _writer = require_writer(ctx)?;
        let db = ctx.data::<DatabasePool>()?.clone();
        let repo = FamilyRepository::new(db);
        let child_ids = match input.child_ids {
            Some(ids) => Some(ids_to_person_ids(ids)?),
            None => None,
        };
        let updated = repo
            .update(
                FamilyId(parse_uuid(&id)?),
                FamilyChanges {
                    father_id: parse_nullable_person_id(input.father_id.into())?,
                    mother_id: parse_nullable_person_id(input.mother_id.into())?,
                    children: child_ids,
                    notes: input.notes.into(),
                    public: input.public,
                },
            )
            .await?;

        match updated {
            Some(family) => Ok(family.into()),
            None => Err(async_graphql::Error::new("Famille introuvable")),
        }
    }

    async fn add_family_child(
        &self,
        ctx: &Context<'_>,
        family_id: ID,
        child_id: ID,
    ) -> async_graphql::Result<FamilyPayload> {
        let _writer = require_writer(ctx)?;
        let db = ctx.data::<DatabasePool>()?.clone();
        let repo = FamilyRepository::new(db);
        let family = repo
            .append_child(
                FamilyId(parse_uuid(&family_id)?),
                PersonId(parse_uuid(&child_id)?),
            )
            .await?;
        Ok(family.into())
    }

    async fn remove_family_child(
        &self,
        ctx: &Context<'_>,
        family_id: ID,
        child_id: ID,
    ) -> async_graphql::Result<FamilyPayload> {
        let _writer = require_writer(ctx)?;
        let db = ctx.data::<DatabasePool>()?.clone();
        let repo = FamilyRepository::new(db);
        let family = repo
            .remove_child(
                FamilyId(parse_uuid(&family_id)?),
                PersonId(parse_uuid(&child_id)?),
            )
            .await?;
        Ok(family.into())
    }

    async fn set_family_privacy(
        &self,
        ctx: &Context<'_>,
        family_id: ID,
        public: bool,
    ) -> async_graphql::Result<FamilyPayload> {
        let _writer = require_writer(ctx)?;
        let db = ctx.data::<DatabasePool>()?.clone();
        let repo = FamilyRepository::new(db);
        let family = repo
            .set_privacy(FamilyId(parse_uuid(&family_id)?), public)
            .await?;
        Ok(family.into())
    }

    async fn add_family_event(
        &self,
        ctx: &Context<'_>,
        family_id: ID,
        event: FamilyEventInput,
    ) -> async_graphql::Result<FamilyEventPayload> {
        let _writer = require_writer(ctx)?;
        let db = ctx.data::<DatabasePool>()?.clone();
        let repo = FamilyRepository::new(db);
        let record = repo
            .add_event(FamilyEventNew {
                family_id: FamilyId(parse_uuid(&family_id)?),
                event_type: event.event_type,
                date: parse_optional_date(event.date)?,
                notes: event.notes,
            })
            .await?;
        Ok(record.into())
    }
}

#[derive(InputObject)]
struct CreatePersonInput {
    first_name: String,
    surname: String,
    surname_prefix: Option<String>,
    nicknames: Option<Vec<String>>,
    sex: SexGql,
    notes: Option<String>,
}

/// Les champs effaçables utilisent `MaybeUndefined` : avec `Option<Option<T>>`,
/// async-graphql confond `null` et champ absent, et il était impossible
/// d'effacer une valeur.
#[derive(InputObject)]
struct UpdatePersonInput {
    first_name: Option<String>,
    surname: Option<String>,
    surname_prefix: MaybeUndefined<String>,
    sex: Option<SexGql>,
    notes: MaybeUndefined<String>,
    public: Option<bool>,
}

#[derive(InputObject)]
struct CreateFamilyInput {
    father_id: Option<ID>,
    mother_id: Option<ID>,
    child_ids: Vec<ID>,
    notes: Option<String>,
    public: Option<bool>,
}

#[derive(InputObject)]
struct UpdateFamilyInput {
    father_id: MaybeUndefined<ID>,
    mother_id: MaybeUndefined<ID>,
    child_ids: Option<Vec<ID>>,
    notes: MaybeUndefined<String>,
    public: Option<bool>,
}

#[derive(InputObject)]
struct FamilyEventInput {
    event_type: String,
    date: Option<String>,
    notes: Option<String>,
}

/// Lien de parenté entre deux personnes (le plus proche en tête).
#[derive(SimpleObject)]
struct RelationshipPayload {
    person1: ID,
    person2: ID,
    /// Degré civil du lien le plus proche (nombre de générations qui
    /// séparent les deux personnes en passant par l'ancêtre commun).
    degree: u32,
    /// Phrase : « Louis Martin est l'arrière-grand-père d'Emma Martin ».
    description: String,
    /// Nom de la parenté de la première personne envers la seconde.
    label: String,
    /// Coefficient de parenté (probabilité qu'un gène tiré au hasard chez
    /// chacune soit identique par descendance).
    kinship: Option<f64>,
    /// Tous les liens trouvés (plusieurs en cas d'implexe), du plus proche
    /// au plus éloigné.
    links: Vec<RelationshipLinkPayload>,
}

#[derive(SimpleObject)]
#[graphql(name = "RelationshipLink")]
struct RelationshipLinkPayload {
    label: String,
    sentence: String,
    generations_from_person1: u32,
    generations_from_person2: u32,
    civil_degree: u32,
    canonical_degree: u32,
    /// Demi-lien : les deux lignées descendent de deux unions différentes.
    half: bool,
    /// Ancêtres communs à la jonction (visibles seulement).
    common_ancestors: Vec<PersonPayload>,
}

#[derive(Clone, SimpleObject)]
#[graphql(complex)]
pub struct PersonPayload {
    /// Identifiant typé, pour les champs calculés (naissance, décès).
    #[graphql(skip)]
    pub(crate) person_id: PersonId,
    id: ID,
    first_name: String,
    surname: String,
    surname_prefix: Option<String>,
    nicknames: Vec<String>,
    sex: SexGql,
    public: bool,
    notes: Option<String>,
    updated_by: Option<ID>,
}

impl PersonPayload {
    /// L'identifiant du wizard auteur de la dernière modification n'est
    /// exposé qu'aux wizards habilités à lire les fiches privées.
    pub(crate) fn for_viewer(person: Person, viewer: &Viewer) -> Self {
        let mut payload = Self::from(person);
        if !viewer.can_read_private() {
            payload.updated_by = None;
        }
        payload
    }
}

impl From<Person> for PersonPayload {
    fn from(person: Person) -> Self {
        Self {
            person_id: person.id,
            id: ID::from(person.id.0.to_string()),
            first_name: person.first_name,
            surname: person.surname,
            surname_prefix: person.surname_prefix,
            nicknames: person.nicknames,
            sex: person.sex.into(),
            public: person.public,
            notes: person.notes,
            updated_by: person.updated_by.map(|wizard| ID::from(wizard.0.to_string())),
        }
    }
}

#[derive(Clone, SimpleObject)]
struct FamilyEventPayload {
    id: ID,
    family_id: ID,
    event_type: String,
    date: Option<String>,
    notes: Option<String>,
}

impl From<FamilyEventRecord> for FamilyEventPayload {
    fn from(record: FamilyEventRecord) -> Self {
        Self {
            id: ID::from(record.id.to_string()),
            family_id: ID::from(record.family_id.0.to_string()),
            event_type: record.event_type,
            date: record.date.map(|d| d.to_string()),
            notes: record.notes,
        }
    }
}

#[derive(Clone, SimpleObject)]
struct FamilyPayload {
    id: ID,
    father_id: Option<ID>,
    mother_id: Option<ID>,
    child_ids: Vec<ID>,
    public: bool,
    notes: Option<String>,
}

impl From<Family> for FamilyPayload {
    fn from(family: Family) -> Self {
        Self {
            id: ID::from(family.id.0.to_string()),
            father_id: family.father.map(|id| ID::from(id.0.to_string())),
            mother_id: family.mother.map(|id| ID::from(id.0.to_string())),
            child_ids: family
                .children
                .into_iter()
                .map(|child| ID::from(child.0.to_string()))
                .collect(),
            public: family.public,
            notes: family.notes,
        }
    }
}

#[derive(Clone, Copy, Enum, Eq, PartialEq)]
enum SexGql {
    Male,
    Female,
    Unknown,
}

impl From<Sex> for SexGql {
    fn from(value: Sex) -> Self {
        match value {
            Sex::Male => SexGql::Male,
            Sex::Female => SexGql::Female,
            Sex::Unknown => SexGql::Unknown,
        }
    }
}

impl From<SexGql> for Sex {
    fn from(value: SexGql) -> Self {
        match value {
            SexGql::Male => Sex::Male,
            SexGql::Female => Sex::Female,
            SexGql::Unknown => Sex::Unknown,
        }
    }
}

fn parse_optional_person_id(value: Option<ID>) -> async_graphql::Result<Option<PersonId>> {
    match value {
        Some(id) => parse_uuid(&id).map(|uuid| Some(PersonId(uuid))),
        None => Ok(None),
    }
}

fn parse_nullable_person_id(
    value: Option<Option<ID>>,
) -> async_graphql::Result<Option<Option<PersonId>>> {
    match value {
        Some(Some(id)) => parse_uuid(&id).map(|uuid| Some(Some(PersonId(uuid)))),
        Some(None) => Ok(Some(None)),
        None => Ok(None),
    }
}

fn ids_to_person_ids(ids: Vec<ID>) -> async_graphql::Result<Vec<PersonId>> {
    ids.into_iter()
        .map(|id| parse_uuid(&id).map(PersonId))
        .collect()
}

fn parse_optional_date(value: Option<String>) -> async_graphql::Result<Option<NaiveDate>> {
    match value {
        Some(raw) => NaiveDate::parse_from_str(&raw, "%Y-%m-%d")
            .map(Some)
            .map_err(|err| async_graphql::Error::new(format!("Date invalide: {err}"))),
        None => Ok(None),
    }
}

pub(crate) fn parse_uuid(id: &ID) -> async_graphql::Result<Uuid> {
    Uuid::parse_str(id.as_str()).map_err(|err| async_graphql::Error::new(err.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borne_de_generations_validee() {
        assert!(check_generations(0).is_err());
        assert_eq!(check_generations(4), Ok(4));
        assert!(check_generations(MAX_ANCESTOR_GENERATIONS).is_ok());
        assert!(check_generations(MAX_ANCESTOR_GENERATIONS + 1).is_err());
        assert!(check_generations(u32::MAX).is_err());
    }

    use auth::WizardIdentity;
    use genealogy_types::Permission;

    fn schema() -> GenealogySchema {
        schema_builder(&Config::default()).finish()
    }

    fn wizard(is_admin: bool, permissions: Vec<Permission>) -> Viewer {
        Viewer::Wizard(WizardIdentity {
            id: WizardId(Uuid::new_v4()),
            username: "test".into(),
            is_admin,
            permissions,
        })
    }

    async fn run(query: &str, viewer: Option<Viewer>) -> async_graphql::Response {
        let mut request = async_graphql::Request::new(query);
        if let Some(viewer) = viewer {
            request = request.data(viewer);
        }
        schema().execute(request).await
    }

    fn error_code(response: &async_graphql::Response) -> Option<String> {
        let ext = response.errors.first()?.extensions.as_ref()?;
        match ext.get("code")? {
            async_graphql::Value::String(code) => Some(code.clone()),
            _ => None,
        }
    }

    const CREATE: &str =
        r#"mutation { createPerson(input: {firstName: "A", surname: "B", sex: MALE}) { id } }"#;

    #[tokio::test]
    async fn mutation_anonyme_refusee() {
        // Sans Viewer dans le contexte (cas par défaut) comme avec un anonyme.
        assert_eq!(error_code(&run(CREATE, None).await).as_deref(), Some("UNAUTHENTICATED"));
        assert_eq!(
            error_code(&run(CREATE, Some(Viewer::Anonymous)).await).as_deref(),
            Some("UNAUTHENTICATED")
        );
    }

    #[tokio::test]
    async fn mutation_en_lecture_seule_refusee() {
        let response = run(CREATE, Some(wizard(false, vec![Permission::ReadAll]))).await;
        assert_eq!(error_code(&response).as_deref(), Some("FORBIDDEN"));
    }

    #[tokio::test]
    async fn toutes_les_mutations_sont_protegees() {
        let id = Uuid::new_v4();
        for mutation in [
            format!(r#"mutation {{ updatePerson(id: "{id}", input: {{firstName: "x"}}) {{ id }} }}"#),
            format!(r#"mutation {{ setPersonPrivacy(id: "{id}", public: false) {{ id }} }}"#),
            r#"mutation { createFamily(input: {childIds: []}) { id } }"#.to_string(),
            format!(r#"mutation {{ updateFamily(id: "{id}", input: {{public: false}}) {{ id }} }}"#),
            format!(r#"mutation {{ addFamilyChild(familyId: "{id}", childId: "{id}") {{ id }} }}"#),
            format!(r#"mutation {{ removeFamilyChild(familyId: "{id}", childId: "{id}") {{ id }} }}"#),
            format!(r#"mutation {{ setFamilyPrivacy(familyId: "{id}", public: false) {{ id }} }}"#),
            format!(r#"mutation {{ addFamilyEvent(familyId: "{id}", event: {{eventType: "x"}}) {{ id }} }}"#),
            format!(r#"mutation {{ setPersonEvent(personId: "{id}", kind: BIRTH, input: {{date: "1850"}}) {{ id }} }}"#),
            format!(r#"mutation {{ clearPersonEvent(personId: "{id}", kind: DEATH) }}"#),
            format!(r#"mutation {{ setMarriage(familyId: "{id}", input: {{place: "Lyon"}}) {{ id }} }}"#),
            format!(r#"mutation {{ clearMarriage(familyId: "{id}") }}"#),
            r#"mutation { createPlace(input: {name: "Lyon"}) { id } }"#.to_string(),
            format!(r#"mutation {{ updatePlace(id: "{id}", input: {{name: "Lyon"}}) {{ id }} }}"#),
            format!(r#"mutation {{ mergePlaces(sourceId: "{id}", targetId: "{id}") {{ id }} }}"#),
            r#"mutation { geocodePlace(query: "Lyon") { label } }"#.to_string(),
        ] {
            let response = run(&mutation, None).await;
            assert_eq!(
                error_code(&response).as_deref(),
                Some("UNAUTHENTICATED"),
                "{mutation}"
            );
        }
    }

    #[tokio::test]
    async fn wizard_id_n_est_plus_accepte_du_client() {
        let response = run(
            r#"mutation { setPersonPrivacy(id: "x", public: false, wizardId: "y") { id } }"#,
            Some(wizard(true, vec![])),
        )
        .await;
        assert!(response.errors[0].message.contains("wizardId"), "{:?}", response.errors);
    }

    fn is_limit_error(response: &async_graphql::Response) -> bool {
        response.errors.iter().any(|e| {
            e.message.contains("too complex") || e.message.contains("nested too deep")
        })
    }

    #[tokio::test]
    async fn requete_trop_profonde_refusee() {
        // Profondeur 12 (> 10).
        let deep = "{ __schema { types { fields { type { ofType { ofType { ofType { ofType { ofType { ofType { ofType { name } } } } } } } } } } } }";
        let response = run(deep, None).await;
        assert!(is_limit_error(&response), "{:?}", response.errors);
        // Profondeur 10 : acceptée.
        let ok = "{ __schema { types { fields { type { ofType { ofType { ofType { ofType { ofType { name } } } } } } } } } }";
        assert!(run(ok, None).await.errors.is_empty());
    }

    #[tokio::test]
    async fn calculs_couteux_en_rafale_refuses() {
        let id = Uuid::new_v4();
        let many: String = (0..6)
            .map(|i| format!(r#"c{i}: consanguinity(personId: "{id}") "#))
            .collect();
        assert!(is_limit_error(&run(&format!("{{ {many} }}"), None).await));

        let deep_ancestors = format!(
            r#"{{ ancestors(personId: "{id}", generations: 30) {{ id firstName surname surnamePrefix nicknames sex public notes updatedBy }} }}"#
        );
        assert!(is_limit_error(&run(&deep_ancestors, None).await));
    }

    /// Page Lieux : 200 lieux avec coordonnées et compteurs.
    #[tokio::test]
    async fn index_des_lieux_accepte() {
        let query = "{ places(search: \"\", limit: 200) { total entries { place { id name locality city county state country latitude longitude } births marriages deaths total } } }";
        let response = run(query, None).await;
        assert!(!is_limit_error(&response), "{:?}", response.errors);
    }

    /// Fiche d'un lieu : 200 événements avec les personnes concernées.
    #[tokio::test]
    async fn fiche_d_un_lieu_acceptee() {
        let id = Uuid::new_v4();
        let ev = "{ date { display phrase year } place { id name } }";
        let summary = format!("id firstName surname surnamePrefix sex public birth {ev} death {ev}");
        let place = "id name locality city county state country latitude longitude coordinatesSource externalRef mapUrl notes";
        let query = format!(
            r#"{{ place(id: "{id}") {{ place {{ {place} }} births marriages deaths total
                events {{ kind date {{ display phrase year }} persons {{ {summary} }} }} }} geocoderEnabled }}"#
        );
        let response = run(&query, None).await;
        assert!(!is_limit_error(&response), "{:?}", response.errors);
    }

    /// Requête exacte de l'onglet Famille et de l'onglet Événements.
    #[tokio::test]
    async fn famille_avec_dates_et_sources_acceptee() {
        let id = Uuid::new_v4();
        let brief = "date { display phrase year } place { id name }";
        let summary = format!("id firstName surname surnamePrefix sex public birth {{ {brief} }} death {{ {brief} }}");
        let place = "id name locality city county state country latitude longitude coordinatesSource externalRef mapUrl notes";
        let full = format!("id date {{ display phrase year }} place {{ {place} }} notes sources {{ id title author publicationInfo repository notes }}");
        let query = format!(
            r#"{{ family(personId: "{id}") {{ parents {{ {summary} }} siblings {{ {summary} }}
                unions {{ familyId marriage {{ {full} }} spouse {{ {summary} }} children {{ {summary} }} }} }} }}"#
        );
        let response = run(&query, None).await;
        assert!(!is_limit_error(&response), "{:?}", response.errors);
    }

    #[tokio::test]
    async fn arbre_et_recherche_avec_dates_acceptes() {
        // Requêtes du frontend avec naissance et décès sur chaque personne.
        let id = Uuid::new_v4();
        // Fragments exacts du frontend (lib/api.ts).
        let ev = "{ date { display phrase year } place { id name } }";
        for query in [
            format!(r#"{{ pedigree(personId: "{id}", generations: 4) {{ sosa generation person {{ id firstName surname surnamePrefix sex public birth {ev} death {ev} }} }} }}"#),
            format!(r#"{{ searchPersons(surname: "x", firstName: "") {{ id firstName surname surnamePrefix sex public birth {ev} death {ev} }} }}"#),
        ] {
            let response = run(&query, None).await;
            assert!(!is_limit_error(&response), "{:?}", response.errors);
        }
    }

    #[tokio::test]
    async fn requete_de_la_fiche_du_frontend_acceptee() {
        // Requête envoyée par PersonDetails (12 générations, maximum de l'UI) :
        // elle doit passer les limites (elle échoue ensuite faute de base).
        let id = Uuid::new_v4();
        let query = format!(
            r#"{{ person(id: "{id}") {{ id firstName surname surnamePrefix nicknames notes public sex }}
                ancestors(personId: "{id}", generations: 12) {{ id firstName surname }}
                consanguinity(personId: "{id}") }}"#
        );
        let response = run(&query, None).await;
        assert!(!is_limit_error(&response), "{:?}", response.errors);
    }
}
