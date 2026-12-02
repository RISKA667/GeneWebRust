use anyhow::{anyhow, bail, Context, Result};
use database::{DatabasePool, WizardRepository};
use genealogy_types::{Permission, Person, PersonId, Sex};
use sqlx::postgres::PgPoolOptions;
use std::env;
use std::io::BufRead;
use tokio::runtime::Runtime;
use uuid::Uuid;

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("ping-db") => Runtime::new()?.block_on(ping_db()),
        Some("seed-person") => {
            let first = args.next().unwrap_or_else(|| "John".into());
            let last = args.next().unwrap_or_else(|| "Doe".into());
            Runtime::new()?.block_on(seed_person(&first, &last))
        }
        Some("create-wizard") => {
            let rest: Vec<String> = args.collect();
            let options = parse_create_wizard(&rest)?;
            Runtime::new()?.block_on(create_wizard(options))
        }
        Some(cmd @ ("import-gedcom" | "import-gw")) => {
            let rest: Vec<String> = args.collect();
            let options = parse_import(&rest)?;
            Runtime::new()?.block_on(import(cmd, options))
        }
        Some("export-gedcom") => {
            let rest: Vec<String> = args.collect();
            let include_private = rest.iter().any(|a| a == "--include-private");
            let path = rest
                .iter()
                .find(|a| !a.starts_with("--"))
                .ok_or_else(|| anyhow!("Utilisation : cli-tools export-gedcom <fichier.ged> [--include-private]"))?;
            Runtime::new()?.block_on(export(path, include_private))
        }
        Some("migrate") => Runtime::new()?.block_on(async {
            let pool = postgres().await?;
            database::MIGRATOR.run(&pool).await?;
            println!("Schéma à jour ({} migrations)", database::MIGRATOR.iter().count());
            Ok(())
        }),
        Some("set-password") => {
            let username = args
                .next()
                .ok_or_else(|| anyhow!("Utilisation : cli-tools set-password <utilisateur>"))?;
            Runtime::new()?.block_on(set_password(&username))
        }
        _ => {
            println!("{USAGE}");
            Ok(())
        }
    }
}

async fn ping_db() -> Result<()> {
    let db = connect().await?;
    db.postgres
        .acquire()
        .await
        .context("Impossible de contacter PostgreSQL")?;
    println!("PostgreSQL OK");
    Ok(())
}

async fn seed_person(first_name: &str, surname: &str) -> Result<()> {
    let db = connect().await?;
    let repo = database::PersonRepository::new(db);
    let now = chrono::Utc::now().naive_utc();
    let person = Person {
        id: PersonId(Uuid::new_v4()),
        first_name: first_name.to_string(),
        surname: surname.to_string(),
        surname_prefix: None,
        nicknames: Vec::new(),
        sex: Sex::Unknown,
        birth: None,
        death: None,
        other_events: Vec::new(),
        occupation: Vec::new(),
        titles: Vec::new(),
        notes: None,
        sources: Vec::new(),
        images: Vec::new(),
        public: true,
        created_at: now,
        updated_at: now,
        updated_by: None,
    };

    repo.create(&person).await?;
    println!("Personne {} {} insérée", first_name, surname);
    Ok(())
}

async fn connect() -> Result<DatabasePool> {
    DatabasePool::new(
        &env::var("DATABASE_URL").unwrap_or_else(|_| "postgres://localhost/geneweb".into()),
        &env::var("REDIS_URL").unwrap_or_else(|_| "redis://127.0.0.1/".into()),
    )
    .await
}

const USAGE: &str = "Utilisation :
  cli-tools ping-db
  cli-tools migrate
  cli-tools seed-person [prénom] [nom]
  cli-tools create-wizard <utilisateur> <email> [--admin] [--permissions ReadAll,WriteAll,...]
  cli-tools set-password <utilisateur>
  cli-tools import-gedcom <fichier.ged> [--dry-run] [--allow-nonempty] [--no-living-rule]
  cli-tools import-gw <fichier.gw> [--dry-run] [--allow-nonempty] [--no-living-rule]
  cli-tools export-gedcom <fichier.ged> [--include-private]

Le mot de passe est lu dans la variable WIZARD_PASSWORD, sinon sur la première
ligne de l'entrée standard (au moins 12 caractères).";

#[derive(Debug, PartialEq)]
struct CreateWizardOptions {
    username: String,
    email: String,
    is_admin: bool,
    permissions: Vec<String>,
}

fn parse_create_wizard(args: &[String]) -> Result<CreateWizardOptions> {
    let mut positional = Vec::new();
    let mut is_admin = false;
    let mut permissions = Vec::new();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--admin" => is_admin = true,
            "--permissions" => {
                let list = iter
                    .next()
                    .ok_or_else(|| anyhow!("--permissions attend une liste"))?;
                permissions.extend(
                    list.split(',')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(String::from),
                );
            }
            other if other.starts_with("--") => bail!("option inconnue : {other}\n\n{USAGE}"),
            other => positional.push(other.to_string()),
        }
    }
    let [username, email]: [String; 2] = positional
        .try_into()
        .map_err(|_| anyhow!("utilisateur et email attendus\n\n{USAGE}"))?;
    if username.trim().is_empty() || !email.contains('@') {
        bail!("utilisateur vide ou email invalide");
    }
    Ok(CreateWizardOptions {
        username,
        email,
        is_admin,
        permissions,
    })
}

fn parse_permission_names(names: &[String]) -> Result<Vec<Permission>> {
    names
        .iter()
        .map(|name| {
            serde_json::from_value(serde_json::Value::String(name.clone()))
                .map_err(|_| anyhow!("permission inconnue : {name}"))
        })
        .collect()
}

fn read_password() -> Result<String> {
    if let Ok(password) = env::var("WIZARD_PASSWORD") {
        return Ok(password);
    }
    eprintln!("Mot de passe (une ligne sur l'entrée standard) :");
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

async fn wizard_repository() -> Result<WizardRepository> {
    let url = env::var("DATABASE_URL").unwrap_or_else(|_| "postgres://localhost/geneweb".into());
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .context("Impossible de contacter PostgreSQL")?;
    Ok(WizardRepository::new(pool))
}

async fn create_wizard(options: CreateWizardOptions) -> Result<()> {
    let permissions = parse_permission_names(&options.permissions)?;
    let hash = auth::password::hash_password(&read_password()?)?;
    let repo = wizard_repository().await?;
    let id = repo
        .create(
            &options.username,
            &options.email,
            &hash,
            options.is_admin,
            &permissions,
        )
        .await?;
    println!(
        "Wizard {} créé ({}){}",
        options.username,
        id.0,
        if options.is_admin { ", administrateur" } else { "" }
    );
    Ok(())
}

async fn set_password(username: &str) -> Result<()> {
    let hash = auth::password::hash_password(&read_password()?)?;
    if !wizard_repository().await?.set_password_hash(username, &hash).await? {
        bail!("wizard introuvable : {username}");
    }
    println!("Mot de passe de {username} mis à jour");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn options_completes() {
        let o = parse_create_wizard(&args(&[
            "alice",
            "alice@example.org",
            "--admin",
            "--permissions",
            "ReadAll, WriteAll",
        ]))
        .unwrap();
        assert_eq!(
            o,
            CreateWizardOptions {
                username: "alice".into(),
                email: "alice@example.org".into(),
                is_admin: true,
                permissions: vec!["ReadAll".into(), "WriteAll".into()],
            }
        );
        assert_eq!(parse_permission_names(&o.permissions).unwrap().len(), 2);
    }

    #[test]
    fn erreurs_de_saisie() {
        assert!(parse_create_wizard(&args(&["alice"])).is_err());
        assert!(parse_create_wizard(&args(&["alice", "pas-un-email"])).is_err());
        assert!(parse_create_wizard(&args(&["alice", "a@b.c", "--inconnue"])).is_err());
        assert!(parse_permission_names(&["Dieu".into()]).is_err());
    }
}

#[derive(Debug, PartialEq)]
struct ImportOptions {
    path: String,
    dry_run: bool,
    allow_nonempty: bool,
    living_rule: bool,
}

fn parse_import(args: &[String]) -> Result<ImportOptions> {
    let mut options = ImportOptions {
        path: String::new(),
        dry_run: false,
        allow_nonempty: false,
        living_rule: true,
    };
    for arg in args {
        match arg.as_str() {
            "--dry-run" => options.dry_run = true,
            "--allow-nonempty" => options.allow_nonempty = true,
            "--no-living-rule" => options.living_rule = false,
            other if other.starts_with("--") => bail!("option inconnue : {other}\n\n{USAGE}"),
            other if options.path.is_empty() => options.path = other.to_string(),
            other => bail!("argument en trop : {other}"),
        }
    }
    if options.path.is_empty() {
        bail!("fichier attendu\n\n{USAGE}");
    }
    Ok(options)
}

async fn postgres() -> Result<sqlx::PgPool> {
    let url = env::var("DATABASE_URL").unwrap_or_else(|_| "postgres://localhost/geneweb".into());
    PgPoolOptions::new()
        .max_connections(2)
        .connect(&url)
        .await
        .context("Impossible de contacter PostgreSQL")
}

async fn import(command: &str, options: ImportOptions) -> Result<()> {
    let bytes = std::fs::read(&options.path).with_context(|| format!("lecture de {}", options.path))?;
    let started = std::time::Instant::now();
    let mut batch = if command == "import-gw" {
        interchange::gw::read_gw(&bytes)
    } else {
        interchange::gedcom::read_gedcom(&bytes)
    };
    let living = if options.living_rule {
        use chrono::Datelike;
        batch.apply_living_rule(chrono::Utc::now().year())
    } else {
        0
    };
    println!(
        "Lu : {} personnes, {} familles ({} avertissements) en {:.1} s",
        batch.persons.len(),
        batch.families.len(),
        batch.warnings.len(),
        started.elapsed().as_secs_f64()
    );
    if options.living_rule {
        println!("Protection des vivants : {living} fiches rendues privées (désactivable avec --no-living-rule)");
    }
    for w in batch.warnings.iter().take(30) {
        if w.line > 0 {
            println!("  ligne {} : {}", w.line, w.message);
        } else {
            println!("  {}", w.message);
        }
    }
    if batch.warnings.len() > 30 {
        println!("  … et {} autres avertissements", batch.warnings.len() - 30);
    }

    let pool = postgres().await?;
    let started = std::time::Instant::now();
    let report =
        database::import_batch(&pool, &batch, None, options.allow_nonempty, options.dry_run).await?;
    println!(
        "{} : {} personnes ({} privées), {} familles, {} événements, {} sources, \
         {} lieux créés, {} lieux existants réutilisés, en {:.1} s",
        if report.dry_run { "Essai (rien n'est écrit)" } else { "Importé" },
        report.persons,
        report.private_persons,
        report.families,
        report.events,
        report.sources,
        report.places_created,
        report.places_reused,
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

async fn export(path: &str, include_private: bool) -> Result<()> {
    let pool = postgres().await?;
    let batch = database::export_batch(&pool, include_private).await?;
    let text = interchange::gedcom::write_gedcom(&batch, "Roglo");
    std::fs::write(path, &text).with_context(|| format!("écriture de {path}"))?;
    println!(
        "Exporté : {} personnes, {} familles{} vers {path} ({} octets, GEDCOM 5.5.1 UTF-8)",
        batch.persons.len(),
        batch.families.len(),
        if include_private { ", fiches privées comprises" } else { " (fiches publiques seulement)" },
        text.len()
    );
    Ok(())
}

#[cfg(test)]
mod import_tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn options_d_import() {
        let o = parse_import(&args(&["arbre.ged", "--dry-run", "--no-living-rule"])).unwrap();
        assert_eq!(
            o,
            ImportOptions {
                path: "arbre.ged".into(),
                dry_run: true,
                allow_nonempty: false,
                living_rule: false
            }
        );
        assert!(parse_import(&args(&[])).is_err());
        assert!(parse_import(&args(&["a.ged", "b.ged"])).is_err());
        assert!(parse_import(&args(&["a.ged", "--force"])).is_err());
    }
}
