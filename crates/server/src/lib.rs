//! Serveur Roglo : API GraphQL et REST (Axum + async-graphql).
//!
//! Bibliothèque utilisée par le binaire (`main.rs`) et par les tests
//! d'intégration (`tests/`) : [`build_state`] assemble l'état, [`app`] la
//! table de routage avec ses couches de protection, [`run`] démarre le
//! serveur.

mod auth_routes;
pub mod config;
mod events_api;
pub mod geocoder;
mod graphql;
mod places_api;
mod rest;
mod security;
mod tree;

use std::env;
use std::net::SocketAddr;
use std::sync::Arc;

use anyhow::{Context, Result};
use async_graphql::http::GraphQLPlaygroundConfig;
use async_graphql::parser::types::OperationType;
use async_graphql::ServerError;
use async_graphql_axum::{GraphQLRequest, GraphQLResponse};
use axum::http::{header, HeaderValue, Method};
use axum::{
    extract::State,
    middleware,
    response::{Html, IntoResponse, Response},
    routing::{get, post},
    Router,
};
use database::{DatabasePool, RateCounter, SessionStore};
use tokio::signal;
use tower_http::cors::CorsLayer;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::timeout::TimeoutLayer;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

use crate::config::Config;
use crate::graphql::{schema_builder, GenealogySchema};
use crate::security::CurrentViewer;

#[derive(Clone)]
pub struct AppState {
    pub db: DatabasePool,
    pub schema: GenealogySchema,
    pub sessions: SessionStore,
    pub counter: RateCounter,
    pub config: Arc<Config>,
}

/// Assemble l'état partagé : schéma GraphQL (avec ses limites), sessions,
/// compteurs, configuration.
pub fn build_state(db: DatabasePool, config: Arc<Config>, geocoder: Option<Arc<geocoder::Geocoder>>) -> AppState {
    let schema = schema_builder(&config)
        .data(db.clone())
        .data(places_api::GeocoderHandle(geocoder))
        .finish();
    AppState {
        sessions: SessionStore::new(db.redis.clone(), config.session_ttl_seconds),
        counter: RateCounter::new(db.redis.clone()),
        db,
        schema,
        config,
    }
}

/// Démarre le serveur d'après l'environnement (voir le README).
pub async fn run() -> Result<()> {
    tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::from_default_env())
        .with(tracing_subscriber::fmt::layer())
        .init();

    let config = Arc::new(Config::from_env().map_err(anyhow::Error::msg)?);

    let db = DatabasePool::new(
        &env::var("DATABASE_URL").unwrap_or_else(|_| "postgres://localhost/geneweb".into()),
        &env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1/".into()),
    )
    .await?;

    let geocoder = match &config.geocoder_url {
        Some(url) => {
            tracing::info!("géocodage activé : {url}");
            Some(Arc::new(geocoder::Geocoder::new(url, &config.geocoder_user_agent)?))
        }
        None => None,
    };
    let state = build_state(db, config.clone(), geocoder);

    let app = app(state)?;

    let addr = "0.0.0.0:3000";
    tracing::info!("🚀 GeneWeb Rust server listening on {addr}");

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;

    Ok(())
}

/// Application complète : routes et couches de protection.
pub fn app(state: AppState) -> Result<Router> {
    let config = state.config.clone();
    let mut router = routes();
    if config.enable_playground {
        router = router.route("/playground", get(graphql_playground));
    }
    Ok(router
        // Couches appliquées de l'extérieur vers l'intérieur : CORS, délai
        // maximal, taille du corps, puis adresse client + débit.
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security::rate_limit,
        ))
        .layer(RequestBodyLimitLayer::new(config.max_body_bytes))
        .layer(TimeoutLayer::new(config.request_timeout))
        .layer(cors_layer(&config)?)
        .with_state(state))
}

/// Table de routage. Axum 0.8 attend la syntaxe `{param}` pour les segments
/// dynamiques (l'ancienne syntaxe `:param` provoque un panic au démarrage).
fn routes() -> Router<AppState> {
    Router::new()
        .route("/", get(index))
        .route("/api/graphql", get(graphql_handler).post(graphql_handler))
        .route("/api/persons/{id}", get(rest::get_person))
        .route("/api/search", get(rest::search_persons))
        .route("/api/auth/login", post(auth_routes::login))
        .route("/api/auth/logout", post(auth_routes::logout))
        .route("/api/auth/me", get(auth_routes::me))
}

/// CORS : seules les origines configurées peuvent appeler l'API avec leurs
/// cookies. Sans configuration, aucune requête cross-origin n'est permise.
fn cors_layer(config: &Config) -> Result<CorsLayer> {
    let origins = config
        .cors_allowed_origins
        .iter()
        .map(|origin| {
            HeaderValue::from_str(origin).with_context(|| format!("origine CORS invalide : {origin}"))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(CorsLayer::new()
        .allow_origin(origins)
        .allow_credentials(true)
        .allow_methods([Method::GET, Method::POST])
        .allow_headers([header::CONTENT_TYPE]))
}

async fn shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("échec de l'écoute de CTRL+C");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("Impossible de créer le signal")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

async fn index() -> &'static str {
    "Genealogy API prête - consultez /api/graphql"
}

/// Une requête GraphQL contient-elle une mutation ?
fn contains_mutation(query: &str) -> bool {
    async_graphql::parser::parse_query(query)
        .map(|doc| {
            doc.operations
                .iter()
                .any(|(_, op)| op.node.ty == OperationType::Mutation)
        })
        .unwrap_or(false)
}

async fn graphql_handler(
    State(state): State<AppState>,
    method: Method,
    CurrentViewer(viewer): CurrentViewer,
    req: GraphQLRequest,
) -> Response {
    let request = req.into_inner();
    // Les mutations n'acceptent que POST : un lien ou une image ne doit
    // jamais pouvoir déclencher une modification.
    if method == Method::GET && contains_mutation(&request.query) {
        let response = async_graphql::Response::from_errors(vec![ServerError::new(
            "Les mutations doivent être envoyées en POST",
            None,
        )]);
        return GraphQLResponse::from(response).into_response();
    }
    // Chargeurs par requête : les naissances et décès d'une liste de
    // personnes sont lus en une fois.
    let request = request
        .data(viewer)
        .data(events_api::PersonEventsLoader::data_loader(state.db.postgres.clone()));
    GraphQLResponse::from(state.schema.execute(request).await).into_response()
}

async fn graphql_playground() -> Html<String> {
    Html(async_graphql::http::playground_source(
        GraphQLPlaygroundConfig::new("/api/graphql"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_table_de_routage_se_construit_sans_panic() {
        let _ = routes();
    }

    #[test]
    fn detection_des_mutations() {
        assert!(contains_mutation("mutation { setPersonPrivacy(id: \"x\", public: true) { id } }"));
        assert!(contains_mutation("query A { a } mutation B { b }"));
        assert!(!contains_mutation("{ person(id: \"x\") { id } }"));
        assert!(!contains_mutation("query { a }"));
        assert!(!contains_mutation("pas du graphql"));
    }

    #[test]
    fn cors_sans_origine_et_avec_origines() {
        assert!(cors_layer(&Config::default()).is_ok());
        let config = Config {
            cors_allowed_origins: vec!["https://admin.example".into()],
            ..Config::default()
        };
        assert!(cors_layer(&config).is_ok());
        let invalid = Config {
            cors_allowed_origins: vec!["https://a\nb".into()],
            ..Config::default()
        };
        assert!(cors_layer(&invalid).is_err());
    }
}
