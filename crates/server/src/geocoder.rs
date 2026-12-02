//! Géocodage des lieux avec un service compatible Nominatim (OpenStreetMap).
//!
//! Optionnel : activé par `GEOCODER_URL` (par exemple
//! `https://nominatim.openstreetmap.org`). La politique d'usage du service
//! public impose un User-Agent identifiant l'application (`GEOCODER_USER_AGENT`)
//! et au plus une requête par seconde, ce que ce client garantit pour
//! l'ensemble du serveur. Seul le nom du lieu cherché est envoyé.

use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use serde::Deserialize;
use tokio::sync::Mutex;

/// Intervalle minimal entre deux requêtes (politique Nominatim).
const MIN_INTERVAL: Duration = Duration::from_secs(1);
const MAX_RESULTS: usize = 5;

/// Proposition de géocodage.
#[derive(Debug, Clone, PartialEq)]
pub struct GeocodeCandidate {
    /// Libellé complet renvoyé par le service.
    pub label: String,
    pub latitude: f64,
    pub longitude: f64,
    pub locality: Option<String>,
    pub city: Option<String>,
    /// Département (France), comté…
    pub county: Option<String>,
    /// Région, État…
    pub state: Option<String>,
    pub country: Option<String>,
    /// Référence OpenStreetMap : « osm:relation/120965 ».
    pub external_ref: Option<String>,
}

#[derive(Deserialize)]
struct NominatimPlace {
    display_name: String,
    lat: String,
    lon: String,
    osm_type: Option<String>,
    osm_id: Option<u64>,
    #[serde(default)]
    address: NominatimAddress,
}

#[derive(Deserialize, Default)]
struct NominatimAddress {
    hamlet: Option<String>,
    suburb: Option<String>,
    village: Option<String>,
    town: Option<String>,
    city: Option<String>,
    municipality: Option<String>,
    county: Option<String>,
    state: Option<String>,
    country: Option<String>,
}

/// Convertit une réponse `format=jsonv2&addressdetails=1`. Les résultats
/// sans coordonnées exploitables sont ignorés.
pub fn parse_nominatim(body: &str) -> Result<Vec<GeocodeCandidate>> {
    let places: Vec<NominatimPlace> =
        serde_json::from_str(body).context("réponse de géocodage illisible")?;
    Ok(places
        .into_iter()
        .filter_map(|p| {
            let latitude: f64 = p.lat.parse().ok()?;
            let longitude: f64 = p.lon.parse().ok()?;
            if !(-90.0..=90.0).contains(&latitude) || !(-180.0..=180.0).contains(&longitude) {
                return None;
            }
            let a = p.address;
            Some(GeocodeCandidate {
                label: p.display_name,
                latitude,
                longitude,
                locality: a.hamlet.or(a.suburb),
                city: a.city.or(a.town).or(a.village).or(a.municipality),
                county: a.county,
                state: a.state,
                country: a.country,
                external_ref: match (p.osm_type, p.osm_id) {
                    (Some(t), Some(id)) => Some(format!("osm:{t}/{id}")),
                    _ => None,
                },
            })
        })
        .take(MAX_RESULTS)
        .collect())
}

pub struct Geocoder {
    client: reqwest::Client,
    search_url: String,
    last_call: Mutex<Option<Instant>>,
}

impl Geocoder {
    pub fn new(base_url: &str, user_agent: &str) -> Result<Self> {
        if user_agent.trim().is_empty() {
            return Err(anyhow!(
                "GEOCODER_USER_AGENT est obligatoire quand GEOCODER_URL est défini \
                 (politique d'usage de Nominatim)"
            ));
        }
        let client = reqwest::Client::builder()
            .user_agent(user_agent.trim())
            .timeout(Duration::from_secs(10))
            .build()?;
        Ok(Self {
            client,
            search_url: format!("{}/search", base_url.trim_end_matches('/')),
            last_call: Mutex::new(None),
        })
    }

    /// Cherche un lieu par son nom (5 propositions au plus, en français).
    pub async fn search(&self, query: &str) -> Result<Vec<GeocodeCandidate>> {
        let query = query.trim();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        // Une requête par seconde au plus, pour tout le serveur : le verrou
        // est gardé jusqu'à l'envoi.
        let mut last = self.last_call.lock().await;
        if let Some(previous) = *last {
            let elapsed = previous.elapsed();
            if elapsed < MIN_INTERVAL {
                tokio::time::sleep(MIN_INTERVAL - elapsed).await;
            }
        }
        let response = self
            .client
            .get(&self.search_url)
            .query(&[
                ("q", query),
                ("format", "jsonv2"),
                ("addressdetails", "1"),
                ("limit", "5"),
                ("accept-language", "fr"),
            ])
            .send()
            .await;
        *last = Some(Instant::now());
        drop(last);

        let response = response.context("service de géocodage injoignable")?;
        if !response.status().is_success() {
            return Err(anyhow!(
                "le service de géocodage a répondu {}",
                response.status()
            ));
        }
        parse_nominatim(&response.text().await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LYON: &str = r#"[
      {"place_id": 1, "osm_type": "relation", "osm_id": 120965, "lat": "45.7578137",
       "lon": "4.8320114", "display_name": "Lyon, Métropole de Lyon, Rhône, Auvergne-Rhône-Alpes, France métropolitaine, France",
       "address": {"city": "Lyon", "county": "Métropole de Lyon", "state": "Auvergne-Rhône-Alpes",
                   "country": "France", "country_code": "fr"}},
      {"place_id": 2, "osm_type": "node", "osm_id": 42, "lat": "pas un nombre", "lon": "4.8",
       "display_name": "Lieu cassé", "address": {}},
      {"place_id": 3, "osm_type": "node", "osm_id": 7, "lat": "48.1", "lon": "-1.6",
       "display_name": "La Lande, Saint-Martin, Ille-et-Vilaine, France",
       "address": {"hamlet": "La Lande", "village": "Saint-Martin", "county": "Ille-et-Vilaine",
                   "country": "France"}}
    ]"#;

    #[test]
    fn reponse_nominatim() {
        let found = parse_nominatim(LYON).unwrap();
        assert_eq!(found.len(), 2, "le résultat sans coordonnées est ignoré");
        let lyon = &found[0];
        assert_eq!((lyon.latitude, lyon.longitude), (45.7578137, 4.8320114));
        assert_eq!(lyon.city.as_deref(), Some("Lyon"));
        assert_eq!(lyon.county.as_deref(), Some("Métropole de Lyon"));
        assert_eq!(lyon.external_ref.as_deref(), Some("osm:relation/120965"));
        let hameau = &found[1];
        assert_eq!(hameau.locality.as_deref(), Some("La Lande"));
        assert_eq!(hameau.city.as_deref(), Some("Saint-Martin"));
    }

    #[test]
    fn reponse_vide_ou_illisible() {
        assert!(parse_nominatim("[]").unwrap().is_empty());
        assert!(parse_nominatim("<html>").is_err());
    }

    #[test]
    fn user_agent_obligatoire() {
        assert!(Geocoder::new("https://exemple.org", " ").is_err());
        assert!(Geocoder::new("https://exemple.org/", "Roglo (contact@exemple.org)").is_ok());
    }
}
