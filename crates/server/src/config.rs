//! Configuration du serveur, lue dans l'environnement. Les valeurs par
//! défaut sont celles d'une production prudente.

use std::collections::HashMap;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Ajoute l'attribut `Secure` au cookie de session (`COOKIE_SECURE`).
    /// À ne désactiver que pour un développement en HTTP hors `localhost`.
    pub cookie_secure: bool,
    /// Durée de vie d'une session (`SESSION_TTL_SECONDS`).
    pub session_ttl_seconds: u64,
    /// Origines autorisées à appeler l'API avec cookies
    /// (`CORS_ALLOWED_ORIGINS`, séparées par des virgules). Vide : aucune
    /// requête cross-origin autorisée (le frontend passe par un proxy).
    pub cors_allowed_origins: Vec<String>,
    /// Se fier à `X-Forwarded-For` pour l'adresse du client (`TRUST_PROXY`).
    /// Uniquement derrière un reverse proxy qui réécrit cet en-tête.
    pub trust_proxy: bool,
    /// Requêtes autorisées par adresse IP et par minute
    /// (`RATE_LIMIT_PER_MINUTE`, 0 pour désactiver).
    pub rate_limit_per_minute: u64,
    /// Échecs de connexion tolérés par IP sur la fenêtre de verrouillage
    /// (`LOGIN_MAX_FAILURES_PER_IP`).
    pub login_max_failures_per_ip: u64,
    /// Échecs de connexion tolérés par compte sur la fenêtre de verrouillage
    /// (`LOGIN_MAX_FAILURES_PER_USER`).
    pub login_max_failures_per_user: u64,
    /// Fenêtre de verrouillage après trop d'échecs (`LOGIN_LOCKOUT_SECONDS`).
    pub login_lockout_seconds: u64,
    /// Délai maximal de traitement d'une requête (`REQUEST_TIMEOUT_SECONDS`).
    pub request_timeout: Duration,
    /// Taille maximale d'un corps de requête (`MAX_BODY_BYTES`).
    pub max_body_bytes: usize,
    /// Profondeur maximale d'une requête GraphQL (`GRAPHQL_MAX_DEPTH`).
    pub graphql_max_depth: usize,
    /// Complexité maximale d'une requête GraphQL (`GRAPHQL_MAX_COMPLEXITY`).
    pub graphql_max_complexity: usize,
    /// Sert l'interface Playground sur `/playground` (`ENABLE_PLAYGROUND`).
    pub enable_playground: bool,
    /// Service de géocodage compatible Nominatim (`GEOCODER_URL`), par
    /// exemple `https://nominatim.openstreetmap.org`. Absent : désactivé.
    pub geocoder_url: Option<String>,
    /// User-Agent identifiant l'application auprès du service de géocodage
    /// (`GEOCODER_USER_AGENT`), obligatoire avec `GEOCODER_URL`.
    pub geocoder_user_agent: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            cookie_secure: true,
            session_ttl_seconds: 12 * 3600,
            cors_allowed_origins: Vec::new(),
            trust_proxy: false,
            rate_limit_per_minute: 300,
            login_max_failures_per_ip: 20,
            login_max_failures_per_user: 5,
            login_lockout_seconds: 15 * 60,
            request_timeout: Duration::from_secs(30),
            max_body_bytes: 256 * 1024,
            graphql_max_depth: 10,
            graphql_max_complexity: 1000,
            enable_playground: true,
            geocoder_url: None,
            geocoder_user_agent: String::new(),
        }
    }
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        Self::from_map(&std::env::vars().collect())
    }

    /// Lecture depuis un dictionnaire (testable). Une valeur présente mais
    /// invalide est une erreur : mieux vaut refuser de démarrer que de
    /// retomber silencieusement sur une valeur inattendue.
    pub fn from_map(vars: &HashMap<String, String>) -> Result<Self, String> {
        let d = Config::default();
        Ok(Self {
            cookie_secure: parse_bool(vars, "COOKIE_SECURE", d.cookie_secure)?,
            session_ttl_seconds: parse_num(vars, "SESSION_TTL_SECONDS", d.session_ttl_seconds)?,
            cors_allowed_origins: vars
                .get("CORS_ALLOWED_ORIGINS")
                .map(|v| {
                    v.split(',')
                        .map(str::trim)
                        .filter(|o| !o.is_empty())
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default(),
            trust_proxy: parse_bool(vars, "TRUST_PROXY", d.trust_proxy)?,
            rate_limit_per_minute: parse_num(
                vars,
                "RATE_LIMIT_PER_MINUTE",
                d.rate_limit_per_minute,
            )?,
            login_max_failures_per_ip: parse_num(
                vars,
                "LOGIN_MAX_FAILURES_PER_IP",
                d.login_max_failures_per_ip,
            )?,
            login_max_failures_per_user: parse_num(
                vars,
                "LOGIN_MAX_FAILURES_PER_USER",
                d.login_max_failures_per_user,
            )?,
            login_lockout_seconds: parse_num(
                vars,
                "LOGIN_LOCKOUT_SECONDS",
                d.login_lockout_seconds,
            )?,
            request_timeout: Duration::from_secs(parse_num(
                vars,
                "REQUEST_TIMEOUT_SECONDS",
                d.request_timeout.as_secs(),
            )?),
            max_body_bytes: parse_num(vars, "MAX_BODY_BYTES", d.max_body_bytes)?,
            graphql_max_depth: parse_num(vars, "GRAPHQL_MAX_DEPTH", d.graphql_max_depth)?,
            graphql_max_complexity: parse_num(
                vars,
                "GRAPHQL_MAX_COMPLEXITY",
                d.graphql_max_complexity,
            )?,
            enable_playground: parse_bool(vars, "ENABLE_PLAYGROUND", d.enable_playground)?,
            geocoder_url: vars
                .get("GEOCODER_URL")
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()),
            geocoder_user_agent: vars.get("GEOCODER_USER_AGENT").cloned().unwrap_or_default(),
        })
    }
}

fn parse_bool(vars: &HashMap<String, String>, key: &str, default: bool) -> Result<bool, String> {
    match vars.get(key).map(|v| v.trim().to_ascii_lowercase()) {
        None => Ok(default),
        Some(v) => match v.as_str() {
            "1" | "true" | "yes" | "on" => Ok(true),
            "0" | "false" | "no" | "off" => Ok(false),
            _ => Err(format!("{key} : booléen attendu, reçu « {v} »")),
        },
    }
}

fn parse_num<T: std::str::FromStr>(
    vars: &HashMap<String, String>,
    key: &str,
    default: T,
) -> Result<T, String> {
    match vars.get(key) {
        None => Ok(default),
        Some(v) => v
            .trim()
            .parse()
            .map_err(|_| format!("{key} : nombre attendu, reçu « {v} »")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn valeurs_par_defaut_prudentes() {
        let c = Config::from_map(&HashMap::new()).unwrap();
        assert_eq!(c, Config::default());
        assert!(c.cookie_secure);
        assert!(!c.trust_proxy);
        assert!(c.cors_allowed_origins.is_empty());
    }

    #[test]
    fn surcharge_par_l_environnement() {
        let c = Config::from_map(&vars(&[
            ("COOKIE_SECURE", "false"),
            ("CORS_ALLOWED_ORIGINS", "https://a.example, https://b.example ,"),
            ("RATE_LIMIT_PER_MINUTE", "60"),
            ("REQUEST_TIMEOUT_SECONDS", "5"),
        ]))
        .unwrap();
        assert!(!c.cookie_secure);
        assert_eq!(
            c.cors_allowed_origins,
            vec!["https://a.example", "https://b.example"]
        );
        assert_eq!(c.rate_limit_per_minute, 60);
        assert_eq!(c.request_timeout, Duration::from_secs(5));
    }

    #[test]
    fn valeur_invalide_refusee() {
        assert!(Config::from_map(&vars(&[("COOKIE_SECURE", "peut-être")])).is_err());
        assert!(Config::from_map(&vars(&[("RATE_LIMIT_PER_MINUTE", "-1")])).is_err());
    }
}
