//! Stockage lié à l'authentification : wizards (PostgreSQL), sessions et
//! compteurs de débit (Redis).

use std::future::Future;
use std::time::Duration;

use anyhow::{anyhow, Result};
use genealogy_types::{Permission, WizardId};
use redis::aio::ConnectionManager;
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// Wizard tel que stocké (avec son hachage de mot de passe).
#[derive(Debug, Clone)]
pub struct WizardRecord {
    pub id: WizardId,
    pub username: String,
    pub email: String,
    pub password_hash: String,
    pub is_admin: bool,
    pub permissions: Vec<Permission>,
}

pub struct WizardRepository {
    postgres: PgPool,
}

const WIZARD_COLUMNS: &str = "id, username, email, password_hash, is_admin, permissions";

impl WizardRepository {
    pub fn new(postgres: PgPool) -> Self {
        Self { postgres }
    }

    pub async fn find_by_username(&self, username: &str) -> Result<Option<WizardRecord>> {
        let row = sqlx::query(&format!(
            "SELECT {WIZARD_COLUMNS} FROM wizards WHERE username = $1"
        ))
        .bind(username)
        .fetch_optional(&self.postgres)
        .await?;
        row.map(|r| row_to_wizard(&r)).transpose()
    }

    pub async fn find_by_id(&self, id: WizardId) -> Result<Option<WizardRecord>> {
        let row = sqlx::query(&format!(
            "SELECT {WIZARD_COLUMNS} FROM wizards WHERE id = $1"
        ))
        .bind(id.0)
        .fetch_optional(&self.postgres)
        .await?;
        row.map(|r| row_to_wizard(&r)).transpose()
    }

    /// Crée un wizard. `password_hash` doit déjà être haché (crate `auth`).
    pub async fn create(
        &self,
        username: &str,
        email: &str,
        password_hash: &str,
        is_admin: bool,
        permissions: &[Permission],
    ) -> Result<WizardId> {
        let id = WizardId(Uuid::new_v4());
        sqlx::query(
            r#"
            INSERT INTO wizards (id, username, email, password_hash, is_admin, permissions)
            VALUES ($1, $2, $3, $4, $5, $6)
            "#,
        )
        .bind(id.0)
        .bind(username)
        .bind(email)
        .bind(password_hash)
        .bind(is_admin)
        .bind(serde_json::to_value(permissions)?)
        .execute(&self.postgres)
        .await?;
        Ok(id)
    }

    /// Remplace le mot de passe (déjà haché) d'un wizard.
    pub async fn set_password_hash(&self, username: &str, password_hash: &str) -> Result<bool> {
        let result = sqlx::query("UPDATE wizards SET password_hash = $1 WHERE username = $2")
            .bind(password_hash)
            .bind(username)
            .execute(&self.postgres)
            .await?;
        Ok(result.rows_affected() == 1)
    }
}

fn row_to_wizard(row: &sqlx::postgres::PgRow) -> Result<WizardRecord> {
    let permissions: Option<serde_json::Value> = row.get("permissions");
    let permissions = parse_permissions(permissions.unwrap_or(serde_json::Value::Null));
    Ok(WizardRecord {
        id: WizardId(row.get::<Uuid, _>("id")),
        username: row.get("username"),
        email: row.get("email"),
        password_hash: row.get("password_hash"),
        is_admin: row.get::<Option<bool>, _>("is_admin").unwrap_or(false),
        permissions,
    })
}

/// Lit la colonne JSONB `permissions`. Les valeurs inconnues sont ignorées
/// (avec un avertissement) plutôt que d'accorder ou de bloquer quoi que ce
/// soit par erreur.
fn parse_permissions(value: serde_json::Value) -> Vec<Permission> {
    match value {
        serde_json::Value::Array(items) => items
            .into_iter()
            .filter_map(
                |item| match serde_json::from_value::<Permission>(item.clone()) {
                    Ok(permission) => Some(permission),
                    Err(_) => {
                        tracing::warn!("permission de wizard inconnue ignorée : {item}");
                        None
                    }
                },
            )
            .collect(),
        _ => Vec::new(),
    }
}

/// Délai maximal d'un appel Redis lié aux sessions ou aux compteurs. Quand
/// Redis est arrêté, son client retente la connexion pendant plusieurs
/// secondes : sans cette borne, chaque requête HTTP (qui passe par le
/// limiteur de débit) serait ralentie d'autant.
pub const REDIS_CALL_TIMEOUT: Duration = Duration::from_millis(500);

async fn bounded<T, E>(call: impl Future<Output = Result<T, E>>) -> Result<T>
where
    E: Into<anyhow::Error>,
{
    match tokio::time::timeout(REDIS_CALL_TIMEOUT, call).await {
        Ok(result) => result.map_err(Into::into),
        Err(_) => Err(anyhow!(
            "Redis n'a pas répondu en {} ms",
            REDIS_CALL_TIMEOUT.as_millis()
        )),
    }
}

/// Sessions dans Redis : `session:<sha256(jeton)>` → identifiant du wizard,
/// avec expiration.
#[derive(Clone)]
pub struct SessionStore {
    redis: ConnectionManager,
    ttl_seconds: u64,
}

impl SessionStore {
    pub fn new(redis: ConnectionManager, ttl_seconds: u64) -> Self {
        Self { redis, ttl_seconds }
    }

    pub fn ttl_seconds(&self) -> u64 {
        self.ttl_seconds
    }

    fn key(token_hash: &str) -> String {
        format!("session:{token_hash}")
    }

    /// Enregistre une session pour l'empreinte d'un jeton.
    pub async fn create(&self, token_hash: &str, wizard: WizardId) -> Result<()> {
        let mut conn = self.redis.clone();
        bounded(
            redis::cmd("SET")
                .arg(Self::key(token_hash))
                .arg(wizard.0.to_string())
                .arg("EX")
                .arg(self.ttl_seconds)
                .query_async::<_, ()>(&mut conn),
        )
        .await?;
        Ok(())
    }

    /// Wizard associé à une empreinte de jeton, si la session est valide.
    pub async fn resolve(&self, token_hash: &str) -> Result<Option<WizardId>> {
        let mut conn = self.redis.clone();
        let value: Option<String> = bounded(
            redis::cmd("GET")
                .arg(Self::key(token_hash))
                .query_async(&mut conn),
        )
        .await?;
        value
            .map(|v| {
                Uuid::parse_str(&v)
                    .map(WizardId)
                    .map_err(|err| anyhow!("session corrompue : {err}"))
            })
            .transpose()
    }

    pub async fn revoke(&self, token_hash: &str) -> Result<()> {
        let mut conn = self.redis.clone();
        bounded(
            redis::cmd("DEL")
                .arg(Self::key(token_hash))
                .query_async::<_, ()>(&mut conn),
        )
        .await?;
        Ok(())
    }
}

/// Compteur à fenêtre fixe dans Redis (`INCR` + `EXPIRE`), partagé entre
/// toutes les instances du serveur.
#[derive(Clone)]
pub struct RateCounter {
    redis: ConnectionManager,
}

impl RateCounter {
    pub fn new(redis: ConnectionManager) -> Self {
        Self { redis }
    }

    /// Incrémente le compteur `key` et renvoie sa valeur ainsi que le temps
    /// restant (en secondes) avant sa remise à zéro.
    pub async fn hit(&self, key: &str, window_seconds: u64) -> Result<(u64, u64)> {
        let mut conn = self.redis.clone();
        let (count, ttl): (u64, i64) = bounded(
            redis::pipe()
                .atomic()
                .cmd("INCR")
                .arg(key)
                .cmd("EXPIRE")
                .arg(key)
                .arg(window_seconds)
                .arg("NX")
                .ignore()
                .cmd("TTL")
                .arg(key)
                .query_async(&mut conn),
        )
        .await?;
        let remaining = if ttl > 0 { ttl as u64 } else { window_seconds };
        Ok((count, remaining))
    }

    /// Valeur actuelle sans l'incrémenter.
    pub async fn get(&self, key: &str) -> Result<u64> {
        let mut conn = self.redis.clone();
        let value: Option<u64> = bounded(redis::cmd("GET").arg(key).query_async(&mut conn)).await?;
        Ok(value.unwrap_or(0))
    }

    pub async fn reset(&self, key: &str) -> Result<()> {
        let mut conn = self.redis.clone();
        bounded(redis::cmd("DEL").arg(key).query_async::<_, ()>(&mut conn)).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn permissions_lues_depuis_jsonb() {
        let perms = parse_permissions(json!(["ReadAll", "WriteAll"]));
        assert!(matches!(
            perms.as_slice(),
            [Permission::ReadAll, Permission::WriteAll]
        ));
    }

    #[test]
    fn permissions_inconnues_ou_mal_formees_ignorees() {
        let perms = parse_permissions(json!(["ReadAll", "SuperPouvoir", 42]));
        assert!(matches!(perms.as_slice(), [Permission::ReadAll]));
        assert!(parse_permissions(json!(null)).is_empty());
        assert!(parse_permissions(json!({"ReadAll": true})).is_empty());
    }

    #[test]
    fn serialisation_compatible_avec_la_lecture() {
        let value = serde_json::to_value([Permission::WriteAll]).unwrap();
        assert_eq!(value, json!(["WriteAll"]));
        assert!(matches!(
            parse_permissions(value).as_slice(),
            [Permission::WriteAll]
        ));
    }
}
