//! Sécurité transverse : cookie de session, adresse du client, limitation de
//! débit et identification de l'auteur d'une requête.

use std::net::{IpAddr, SocketAddr};

use auth::token::{hash_session_token, is_well_formed_token};
use auth::{Viewer, WizardIdentity};
use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::{header, request::Parts, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use database::{WizardRecord, WizardRepository};

use crate::AppState;

pub const SESSION_COOKIE: &str = "roglo_session";

/// En-tête `Set-Cookie` d'une nouvelle session : inaccessible au JavaScript
/// (`HttpOnly`) et jamais envoyé par une requête venant d'un autre site
/// (`SameSite=Strict`, protection CSRF).
pub fn session_cookie(token: &str, max_age: u64, secure: bool) -> String {
    format!(
        "{SESSION_COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{}",
        if secure { "; Secure" } else { "" }
    )
}

/// En-tête `Set-Cookie` qui efface la session côté navigateur.
pub fn clear_session_cookie(secure: bool) -> String {
    session_cookie("", 0, secure)
}

/// Jeton de session présent dans les en-têtes `Cookie`, s'il y en a un.
pub fn session_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == SESSION_COOKIE)
        .map(|(_, value)| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// Adresse du client. Derrière un reverse proxy de confiance, on prend la
/// dernière adresse de `X-Forwarded-For` (celle ajoutée par notre proxy) :
/// les précédentes sont fournies par le client et falsifiables.
pub fn client_ip(headers: &HeaderMap, peer: Option<IpAddr>, trust_proxy: bool) -> Option<IpAddr> {
    if trust_proxy {
        let forwarded = headers
            .get_all("x-forwarded-for")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .map(str::trim)
            .rfind(|v| !v.is_empty())
            .and_then(|v| v.parse::<IpAddr>().ok());
        if forwarded.is_some() {
            return forwarded;
        }
    }
    peer
}

/// Adresse du client, calculée une fois par le middleware de débit.
#[derive(Debug, Clone, Copy)]
pub struct ClientIp(pub Option<IpAddr>);

impl ClientIp {
    pub fn key(&self) -> String {
        self.0
            .map(|ip| ip.to_string())
            .unwrap_or_else(|| "inconnue".into())
    }
}

/// Réponse d'erreur JSON homogène.
pub fn json_error(status: StatusCode, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": message }))).into_response()
}

pub fn too_many_requests(retry_after_seconds: u64, message: &str) -> Response {
    let mut response = json_error(StatusCode::TOO_MANY_REQUESTS, message);
    if let Ok(value) = HeaderValue::from_str(&retry_after_seconds.to_string()) {
        response.headers_mut().insert(header::RETRY_AFTER, value);
    }
    response
}

/// Middleware : détermine l'adresse du client puis applique la limite de
/// requêtes par minute et par adresse (compteur Redis partagé entre
/// instances). Si Redis est indisponible, la requête passe (journalisé) :
/// la limitation ne doit pas rendre le site entier indisponible.
pub async fn rate_limit(State(state): State<AppState>, mut req: Request, next: Next) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| addr.ip());
    let ip = ClientIp(client_ip(req.headers(), peer, state.config.trust_proxy));
    req.extensions_mut().insert(ip);

    let limit = state.config.rate_limit_per_minute;
    if limit > 0 {
        let key = format!("ratelimit:ip:{}", ip.key());
        match state.counter.hit(&key, 60).await {
            Ok((count, retry_after)) if count > limit => {
                return too_many_requests(
                    retry_after,
                    "Trop de requêtes, réessaie dans un instant",
                );
            }
            Ok(_) => {}
            Err(err) => tracing::warn!("limitation de débit indisponible : {err}"),
        }
    }
    next.run(req).await
}

pub fn identity_from_record(record: WizardRecord) -> WizardIdentity {
    WizardIdentity {
        id: record.id,
        username: record.username,
        is_admin: record.is_admin,
        permissions: record.permissions,
    }
}

/// Auteur de la requête d'après le cookie de session. Toute anomalie
/// (cookie mal formé, session expirée, wizard supprimé, stockage
/// indisponible) donne un visiteur anonyme : on échoue vers le moins de
/// droits possible.
pub async fn resolve_viewer(state: &AppState, headers: &HeaderMap) -> Viewer {
    let Some(token) = session_token(headers) else {
        return Viewer::Anonymous;
    };
    if !is_well_formed_token(&token) {
        return Viewer::Anonymous;
    }
    let wizard_id = match state.sessions.resolve(&hash_session_token(&token)).await {
        Ok(Some(id)) => id,
        Ok(None) => return Viewer::Anonymous,
        Err(err) => {
            tracing::warn!("lecture de session impossible : {err}");
            return Viewer::Anonymous;
        }
    };
    match WizardRepository::new(state.db.postgres.clone())
        .find_by_id(wizard_id)
        .await
    {
        Ok(Some(record)) => Viewer::Wizard(identity_from_record(record)),
        Ok(None) => Viewer::Anonymous,
        Err(err) => {
            tracing::warn!("lecture du wizard impossible : {err}");
            Viewer::Anonymous
        }
    }
}

/// Extracteur axum de l'auteur de la requête.
pub struct CurrentViewer(pub Viewer);

impl FromRequestParts<AppState> for CurrentViewer {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        Ok(CurrentViewer(resolve_viewer(state, &parts.headers).await))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (k, v) in pairs {
            map.append(
                axum::http::HeaderName::from_bytes(k.as_bytes()).unwrap(),
                HeaderValue::from_str(v).unwrap(),
            );
        }
        map
    }

    #[test]
    fn cookie_de_session_durci() {
        let c = session_cookie("abc", 3600, true);
        assert_eq!(
            c,
            "roglo_session=abc; Path=/; HttpOnly; SameSite=Strict; Max-Age=3600; Secure"
        );
        assert!(!session_cookie("abc", 3600, false).contains("Secure"));
        assert!(clear_session_cookie(true).contains("Max-Age=0"));
    }

    #[test]
    fn lecture_du_cookie() {
        let h = headers(&[("cookie", "theme=sombre; roglo_session=deadbeef; autre=1")]);
        assert_eq!(session_token(&h).as_deref(), Some("deadbeef"));
        let h = headers(&[("cookie", "a=1"), ("cookie", "roglo_session=cafe")]);
        assert_eq!(session_token(&h).as_deref(), Some("cafe"));
        assert_eq!(session_token(&headers(&[("cookie", "roglo_session=")])), None);
        assert_eq!(session_token(&headers(&[("cookie", "xroglo_session=1")])), None);
        assert_eq!(session_token(&HeaderMap::new()), None);
    }

    #[test]
    fn adresse_client_sans_proxy_ignore_x_forwarded_for() {
        let peer: IpAddr = "10.0.0.1".parse().unwrap();
        let h = headers(&[("x-forwarded-for", "1.2.3.4")]);
        assert_eq!(client_ip(&h, Some(peer), false), Some(peer));
    }

    #[test]
    fn adresse_client_derriere_proxy_prend_la_derniere_adresse() {
        let peer: IpAddr = "10.0.0.1".parse().unwrap();
        // Le client a forgé « 6.6.6.6 », le proxy a ajouté la vraie adresse.
        let h = headers(&[("x-forwarded-for", "6.6.6.6, 203.0.113.7")]);
        assert_eq!(
            client_ip(&h, Some(peer), true),
            Some("203.0.113.7".parse().unwrap())
        );
        let h = headers(&[("x-forwarded-for", "n'importe quoi")]);
        assert_eq!(client_ip(&h, Some(peer), true), Some(peer));
    }
}
