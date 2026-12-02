//! Connexion, déconnexion et session courante des wizards.
//!
//! - `POST /api/auth/login`  `{ "username", "password" }` → cookie de session
//! - `POST /api/auth/logout` → supprime la session
//! - `GET  /api/auth/me`     → wizard connecté et ses droits

use auth::password::{dummy_verify, verify_password};
use auth::token::{generate_session_token, hash_session_token, is_well_formed_token};
use auth::Viewer;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use database::WizardRepository;
use serde::{Deserialize, Serialize};

use crate::security::{
    clear_session_cookie, identity_from_record, json_error, session_cookie, session_token,
    too_many_requests, ClientIp, CurrentViewer,
};
use crate::AppState;

const MAX_USERNAME_LEN: usize = 100;
const INVALID_CREDENTIALS: &str = "Identifiants invalides";

#[derive(Deserialize)]
pub struct LoginRequest {
    username: String,
    password: String,
}

#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MeResponse {
    authenticated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    username: Option<String>,
    is_admin: bool,
    can_write: bool,
    can_read_private: bool,
}

impl From<&Viewer> for MeResponse {
    fn from(viewer: &Viewer) -> Self {
        let identity = viewer.identity();
        Self {
            authenticated: identity.is_some(),
            id: identity.map(|w| w.id.0.to_string()),
            username: identity.map(|w| w.username.clone()),
            is_admin: identity.is_some_and(|w| w.is_admin),
            can_write: viewer.can_write(),
            can_read_private: viewer.can_read_private(),
        }
    }
}

pub async fn me(CurrentViewer(viewer): CurrentViewer) -> Json<MeResponse> {
    Json(MeResponse::from(&viewer))
}

/// Clés des compteurs d'échecs (par adresse et par compte).
fn failure_keys(ip: &ClientIp, username: &str) -> (String, String) {
    (
        format!("login:fail:ip:{}", ip.key()),
        format!("login:fail:user:{}", username.to_lowercase()),
    )
}

fn unavailable(err: anyhow::Error) -> Response {
    tracing::error!("connexion impossible : {err}");
    json_error(
        StatusCode::SERVICE_UNAVAILABLE,
        "Service d'authentification indisponible",
    )
}

pub async fn login(
    State(state): State<AppState>,
    Extension(ip): Extension<ClientIp>,
    headers: HeaderMap,
    Json(body): Json<LoginRequest>,
) -> Response {
    let username = body.username.trim().to_string();
    if username.is_empty() || username.len() > MAX_USERNAME_LEN {
        return json_error(StatusCode::UNAUTHORIZED, INVALID_CREDENTIALS);
    }

    // Verrouillage après trop d'échecs, par adresse et par compte.
    let (ip_key, user_key) = failure_keys(&ip, &username);
    let cfg = &state.config;
    for (key, max) in [
        (&ip_key, cfg.login_max_failures_per_ip),
        (&user_key, cfg.login_max_failures_per_user),
    ] {
        match state.counter.get(key).await {
            Ok(count) if count >= max => {
                return too_many_requests(
                    cfg.login_lockout_seconds,
                    "Trop d'échecs de connexion, réessaie plus tard",
                );
            }
            Ok(_) => {}
            Err(err) => return unavailable(err),
        }
    }

    let repo = WizardRepository::new(state.db.postgres.clone());
    let record = match repo.find_by_username(&username).await {
        Ok(record) => record,
        Err(err) => return unavailable(err),
    };

    // Argon2 coûte quelques dizaines de millisecondes de CPU : hors de
    // l'exécuteur. Un compte inconnu passe par une vérification factice de
    // même coût, pour ne pas révéler son inexistence.
    let password = body.password;
    let stored_hash = record.as_ref().map(|r| r.password_hash.clone());
    let valid = tokio::task::spawn_blocking(move || match stored_hash {
        Some(hash) => verify_password(&password, &hash),
        None => {
            dummy_verify(&password);
            false
        }
    })
    .await
    .unwrap_or(false);

    let Some(record) = record.filter(|_| valid) else {
        for key in [&ip_key, &user_key] {
            if let Err(err) = state.counter.hit(key, cfg.login_lockout_seconds).await {
                return unavailable(err);
            }
        }
        tracing::info!(username = %username, ip = %ip.key(), "échec de connexion");
        return json_error(StatusCode::UNAUTHORIZED, INVALID_CREDENTIALS);
    };

    if let Err(err) = state.counter.reset(&user_key).await {
        return unavailable(err);
    }

    // Nouveau jeton à chaque connexion ; l'éventuelle session précédente de
    // ce navigateur est révoquée (pas de fixation de session).
    if let Some(old) = session_token(&headers).filter(|t| is_well_formed_token(t)) {
        let _ = state.sessions.revoke(&hash_session_token(&old)).await;
    }
    let token = generate_session_token();
    if let Err(err) = state
        .sessions
        .create(&hash_session_token(&token), record.id)
        .await
    {
        return unavailable(err);
    }
    tracing::info!(username = %record.username, ip = %ip.key(), "connexion réussie");

    let viewer = Viewer::Wizard(identity_from_record(record));
    let mut response = Json(MeResponse::from(&viewer)).into_response();
    set_cookie(
        &mut response,
        &session_cookie(&token, state.sessions.ttl_seconds(), cfg.cookie_secure),
    );
    response
}

pub async fn logout(State(state): State<AppState>, headers: HeaderMap) -> Response {
    if let Some(token) = session_token(&headers).filter(|t| is_well_formed_token(t)) {
        if let Err(err) = state.sessions.revoke(&hash_session_token(&token)).await {
            return unavailable(err);
        }
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    set_cookie(&mut response, &clear_session_cookie(state.config.cookie_secure));
    response
}

fn set_cookie(response: &mut Response, cookie: &str) {
    if let Ok(value) = HeaderValue::from_str(cookie) {
        response.headers_mut().append(header::SET_COOKIE, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use auth::WizardIdentity;
    use genealogy_types::{Permission, WizardId};
    use uuid::Uuid;

    #[test]
    fn reponse_me_anonyme() {
        let me = MeResponse::from(&Viewer::Anonymous);
        assert!(!me.authenticated && !me.can_write && !me.can_read_private);
        assert_eq!(
            serde_json::to_value(&me).unwrap(),
            serde_json::json!({
                "authenticated": false, "isAdmin": false,
                "canWrite": false, "canReadPrivate": false
            })
        );
    }

    #[test]
    fn reponse_me_redacteur() {
        let id = WizardId(Uuid::new_v4());
        let viewer = Viewer::Wizard(WizardIdentity {
            id,
            username: "alice".into(),
            is_admin: false,
            permissions: vec![Permission::WriteAll],
        });
        let me = MeResponse::from(&viewer);
        assert!(me.authenticated && me.can_write && me.can_read_private && !me.is_admin);
        assert_eq!(me.id, Some(id.0.to_string()));
    }

    #[test]
    fn cles_d_echec_insensibles_a_la_casse() {
        let ip = ClientIp(Some("192.0.2.1".parse().unwrap()));
        let (ip_key, user_key) = failure_keys(&ip, "Alice");
        assert_eq!(ip_key, "login:fail:ip:192.0.2.1");
        assert_eq!(user_key, failure_keys(&ip, "alice").1);
    }
}
