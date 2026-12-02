//! Endpoints REST de compatibilité, soumis aux mêmes règles de
//! confidentialité que GraphQL.

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use database::PersonRepository;
use genealogy_types::{Person, PersonId};
use serde::Deserialize;
use uuid::Uuid;

use crate::security::{json_error, CurrentViewer};
use crate::AppState;

/// Masque les informations réservées aux wizards.
fn redact(mut person: Person, can_read_private: bool) -> Person {
    if !can_read_private {
        person.updated_by = None;
    }
    person
}

/// `GET /api/persons/{id}` : 404 si la fiche n'existe pas ou n'est pas
/// visible (on ne révèle pas l'existence d'une fiche privée).
pub async fn get_person(
    State(state): State<AppState>,
    CurrentViewer(viewer): CurrentViewer,
    Path(id): Path<Uuid>,
) -> Response {
    let repo = PersonRepository::new(state.db.clone());
    match repo.find_by_id(PersonId(id)).await {
        Ok(Some(person)) if viewer.can_see(person.public) => {
            Json(redact(person, viewer.can_read_private())).into_response()
        }
        Ok(_) => json_error(StatusCode::NOT_FOUND, "Personne introuvable"),
        Err(err) => {
            tracing::error!("lecture de personne impossible : {err}");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "Erreur interne")
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    surname: String,
    #[serde(default)]
    first_name: String,
}

/// `GET /api/search?surname=…&first_name=…`
pub async fn search_persons(
    State(state): State<AppState>,
    CurrentViewer(viewer): CurrentViewer,
    Query(query): Query<SearchQuery>,
) -> Response {
    let repo = PersonRepository::new(state.db.clone());
    let can_read_private = viewer.can_read_private();
    match repo
        .search_by_name(&query.surname, &query.first_name, can_read_private)
        .await
    {
        Ok(persons) => Json(
            persons
                .into_iter()
                .map(|p| redact(p, can_read_private))
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(err) => {
            tracing::error!("recherche impossible : {err}");
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "Erreur interne")
        }
    }
}
