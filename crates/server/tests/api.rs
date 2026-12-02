//! Tests d'intégration de l'API : vrai routeur HTTP (en mémoire, sans
//! port), vraie base PostgreSQL et vrai Redis.
//!
//! Chaque test crée sa propre base (`geneweb_test_…`), y applique les
//! migrations, puis la supprime. Variables requises :
//! - `TEST_DATABASE_URL` : connexion d'administration, par exemple
//!   `postgres://postgres:postgres@localhost:5432/postgres` ;
//! - `TEST_REDIS_URL` : par exemple `redis://127.0.0.1:6379`.
//!
//! Ignorés par défaut ; à lancer avec
//! `cargo test -p server --test api -- --include-ignored` (fait en CI).

use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Method, Request, StatusCode};
use axum::Router;
use database::{DatabasePool, WizardRepository};
use genealogy_types::Permission;
use serde_json::{json, Value};
use server::config::Config;
use sqlx::postgres::PgPoolOptions;
use sqlx::PgPool;
use tower::ServiceExt;

const IGNORED: &str = "nécessite PostgreSQL et Redis (TEST_DATABASE_URL, TEST_REDIS_URL)";

struct TestApp {
    router: Router,
    pool: PgPool,
    admin_url: String,
    db_name: String,
    suffix: String,
}

impl TestApp {
    async fn start() -> Self {
        let admin_url = std::env::var("TEST_DATABASE_URL").expect(IGNORED);
        let redis_url = std::env::var("TEST_REDIS_URL").expect(IGNORED);
        let suffix = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
        let db_name = format!("geneweb_test_{suffix}");
        let admin = PgPoolOptions::new().max_connections(1).connect(&admin_url).await.unwrap();
        sqlx::query(&format!("CREATE DATABASE {db_name}")).execute(&admin).await.unwrap();
        admin.close().await;

        let (base, _) = admin_url.rsplit_once('/').unwrap();
        let url = format!("{base}/{db_name}");
        let db = DatabasePool::new(&url, &redis_url).await.unwrap();
        database::MIGRATOR.run(&db.postgres).await.unwrap();

        let config = Config {
            cookie_secure: false,
            rate_limit_per_minute: 0,
            ..Config::default()
        };
        let pool = db.postgres.clone();
        let state = server::build_state(db, Arc::new(config), None);
        let router = server::app(state).unwrap();
        let app = Self {
            router,
            pool,
            admin_url,
            db_name,
            suffix,
        };
        app.create_wizard("admin", true, &[]).await;
        app.create_wizard("lecteur", false, &[Permission::ReadAll]).await;
        app
    }

    /// Les identifiants sont suffixés : les compteurs Redis (verrouillage
    /// après échecs) ne se mélangent pas entre tests parallèles.
    fn user(&self, name: &str) -> String {
        format!("{name}_{}", self.suffix)
    }

    async fn create_wizard(&self, name: &str, admin: bool, permissions: &[Permission]) {
        let hash = auth::password::hash_password("mot de passe de test").unwrap();
        WizardRepository::new(self.pool.clone())
            .create(&self.user(name), &format!("{}@test.invalid", self.user(name)), &hash, admin, permissions)
            .await
            .unwrap();
    }

    async fn send(&self, request: Request<Body>) -> (StatusCode, axum::http::HeaderMap, Value) {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), 10 << 20).await.unwrap();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, headers, body)
    }

    async fn login(&self, name: &str) -> String {
        let request = Request::post("/api/auth/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({"username": self.user(name), "password": "mot de passe de test"}).to_string()))
            .unwrap();
        let (status, headers, _) = self.send(request).await;
        assert_eq!(status, StatusCode::OK, "connexion de {name}");
        let cookie = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        cookie.split(';').next().unwrap().to_string()
    }

    async fn gql(&self, query: &str, variables: Value, cookie: Option<&str>) -> Value {
        let mut request = Request::post("/api/graphql").header(header::CONTENT_TYPE, "application/json");
        if let Some(c) = cookie {
            request = request.header(header::COOKIE, c);
        }
        let request = request
            .body(Body::from(json!({"query": query, "variables": variables}).to_string()))
            .unwrap();
        self.send(request).await.2
    }

    /// Réponse sans erreur, réduite à `data`.
    async fn ok(&self, query: &str, variables: Value, cookie: Option<&str>) -> Value {
        let response = self.gql(query, variables, cookie).await;
        assert!(response.get("errors").is_none(), "{query} → {response}");
        response["data"].clone()
    }

    async fn person_id(&self, first_name: &str) -> String {
        let id: uuid::Uuid = sqlx::query_scalar("SELECT id FROM persons WHERE first_name = $1")
            .bind(first_name)
            .fetch_one(&self.pool)
            .await
            .unwrap();
        id.to_string()
    }

    async fn cleanup(self) {
        self.pool.close().await;
        let admin = PgPoolOptions::new().max_connections(1).connect(&self.admin_url).await.unwrap();
        sqlx::query(&format!("DROP DATABASE IF EXISTS {} WITH (FORCE)", self.db_name))
            .execute(&admin)
            .await
            .unwrap();
    }
}

fn error_code(response: &Value) -> Option<&str> {
    response["errors"][0]["extensions"]["code"].as_str()
}

fn error_message(response: &Value) -> &str {
    response["errors"][0]["message"].as_str().unwrap_or("")
}

const CREATE: &str = "mutation($i: CreatePersonInput!) { createPerson(input: $i) { id updatedBy } }";

#[tokio::test]
#[ignore = "nécessite PostgreSQL et Redis (TEST_DATABASE_URL, TEST_REDIS_URL)"]
async fn securite_et_confidentialite() {
    let app = TestApp::start().await;

    // Mutation anonyme refusée, lecteur refusé.
    let input = json!({"i": {"firstName": "Jean", "surname": "Valjean", "sex": "MALE"}});
    assert_eq!(error_code(&app.gql(CREATE, input.clone(), None).await), Some("UNAUTHENTICATED"));
    let reader = app.login("lecteur").await;
    assert_eq!(error_code(&app.gql(CREATE, input.clone(), Some(&reader)).await), Some("FORBIDDEN"));

    // L'administrateur crée ; l'auteur est celui de la session.
    let admin = app.login("admin").await;
    let created = app.ok(CREATE, input, Some(&admin)).await;
    let id = created["createPerson"]["id"].as_str().unwrap().to_string();
    let me = app.send(Request::get("/api/auth/me").header(header::COOKIE, &admin).body(Body::empty()).unwrap()).await.2;
    assert_eq!(created["createPerson"]["updatedBy"], me["id"]);

    // Fiche privée : invisible pour un visiteur, partout.
    app.ok("mutation($id: ID!) { setPersonPrivacy(id: $id, public: false) { public } }", json!({"id": id}), Some(&admin)).await;
    let q = "query($id: ID!) { person(id: $id) { firstName } }";
    assert_eq!(app.ok(q, json!({"id": id}), None).await["person"], Value::Null);
    assert_eq!(app.ok(q, json!({"id": id}), Some(&reader)).await["person"]["firstName"], "Jean");
    let search = "{ searchPersons(surname: \"Valjean\", firstName: \"\") { id } }";
    assert_eq!(app.ok(search, json!({}), None).await["searchPersons"], json!([]));
    assert_eq!(app.ok(search, json!({}), Some(&admin)).await["searchPersons"].as_array().unwrap().len(), 1);
    let (status, _, _) = app.send(Request::get(format!("/api/persons/{id}")).body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Mutation en GET refusée, corps trop gros refusé, requête trop complexe refusée.
    let get = Request::get("/api/graphql?query=mutation%7BcreatePerson(input%3A%7BfirstName%3A%22x%22%2Csurname%3A%22y%22%2Csex%3AMALE%7D)%7Bid%7D%7D")
        .header(header::COOKIE, &admin)
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.send(get).await.2["errors"][0]["message"], "Les mutations doivent être envoyées en POST");
    let payload = json!({"query": "{ __typename }", "x": "a".repeat(300_000)}).to_string();
    // Avec Content-Length (cas des navigateurs) : refus immédiat en 413.
    let big = Request::post("/api/graphql")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CONTENT_LENGTH, payload.len())
        .body(Body::from(payload.clone()))
        .unwrap();
    assert_eq!(app.send(big).await.0, StatusCode::PAYLOAD_TOO_LARGE);
    // Sans Content-Length : la lecture s'arrête à la limite, requête refusée.
    let streamed = Request::post("/api/graphql")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(payload))
        .unwrap();
    assert!(app.send(streamed).await.0.is_client_error());
    let many: String = (0..6).map(|i| format!("c{i}: consanguinity(personId: \"{id}\") ")).collect();
    assert!(error_message(&app.gql(&format!("{{ {many} }}"), json!({}), None).await).contains("too complex"));

    // Déconnexion : l'ancien cookie ne vaut plus rien.
    let logout = Request::builder().method(Method::POST).uri("/api/auth/logout").header(header::COOKIE, &admin).body(Body::empty()).unwrap();
    assert_eq!(app.send(logout).await.0, StatusCode::NO_CONTENT);
    let input = json!({"i": {"firstName": "X", "surname": "Y", "sex": "MALE"}});
    assert_eq!(error_code(&app.gql(CREATE, input, Some(&admin)).await), Some("UNAUTHENTICATED"));

    app.cleanup().await;
}

#[tokio::test]
#[ignore = "nécessite PostgreSQL et Redis (TEST_DATABASE_URL, TEST_REDIS_URL)"]
async fn evenements_et_lieux() {
    let app = TestApp::start().await;
    let admin = app.login("admin").await;
    let mut ids = Vec::new();
    for first in ["Anne", "Paul"] {
        let r = app.ok(CREATE, json!({"i": {"firstName": first, "surname": "Martin", "sex": "UNKNOWN"}}), Some(&admin)).await;
        ids.push(r["createPerson"]["id"].as_str().unwrap().to_string());
    }
    let set = "mutation($id: ID!, $i: EventInput!) { setPersonEvent(personId: $id, kind: BIRTH, input: $i) { date { display } place { id name } } }";

    // Date incertaine et lieu par nom (créé à la volée).
    let r = app.ok(set, json!({"id": ids[0], "i": {"date": "vers 1850", "place": "Lyon, Rhône",
        "sources": [{"title": "Registre", "repository": "AD69"}]}}), Some(&admin)).await;
    assert_eq!(r["setPersonEvent"]["date"]["display"], "vers 1850");
    let lyon = r["setPersonEvent"]["place"]["id"].as_str().unwrap().to_string();
    // Même nom, autre casse : même lieu.
    let r = app.ok(set, json!({"id": ids[1], "i": {"date": "12/03/1852", "place": "lyon, rhône"}}), Some(&admin)).await;
    assert_eq!(r["setPersonEvent"]["place"]["id"], lyon.as_str());

    // Date impossible refusée.
    let r = app.gql(set, json!({"id": ids[1], "i": {"date": "31/02/1852"}}), Some(&admin)).await;
    assert_eq!(error_message(&r), "Date : cette date n'existe pas dans le calendrier");

    // Index des lieux (visiteur) et fiche.
    let index = app.ok("{ places(search: \"\") { total entries { place { id name } births } } }", json!({}), None).await;
    assert_eq!(index["places"]["entries"][0]["births"], 2);
    let place = app.ok("query($id: ID!) { place(id: $id) { total events { kind persons { firstName } } } }", json!({"id": lyon}), None).await;
    assert_eq!(place["place"]["total"], 2);

    // Homonymes : un nom ambigu est refusé, l'identifiant tranche.
    let create = "mutation($i: PlaceInput!) { createPlace(input: $i) { id } }";
    let sm1 = app.ok(create, json!({"i": {"name": "Saint-Martin", "county": "Isère", "latitude": 45.3, "longitude": 5.7}}), Some(&admin)).await;
    app.ok(create, json!({"i": {"name": "Saint-Martin", "county": "Manche"}}), Some(&admin)).await;
    let r = app.gql(set, json!({"id": ids[1], "i": {"place": "Saint-Martin"}}), Some(&admin)).await;
    assert!(error_message(&r).starts_with("Plusieurs lieux s'appellent"), "{r}");
    let sm1 = sm1["createPlace"]["id"].as_str().unwrap();
    let r = app.ok(set, json!({"id": ids[1], "i": {"placeId": sm1}}), Some(&admin)).await;
    assert_eq!(r["setPersonEvent"]["place"]["id"], sm1);

    // Fusion : l'événement suit le lieu conservé.
    app.ok("mutation($s: ID!, $t: ID!) { mergePlaces(sourceId: $s, targetId: $t) { id } }", json!({"s": sm1, "t": lyon}), Some(&admin)).await;
    let place = app.ok("query($id: ID!) { place(id: $id) { total } }", json!({"id": lyon}), None).await;
    assert_eq!(place["place"]["total"], 2);

    app.cleanup().await;
}

#[tokio::test]
#[ignore = "nécessite PostgreSQL et Redis (TEST_DATABASE_URL, TEST_REDIS_URL)"]
async fn import_gw_parentes_et_consanguinite() {
    let app = TestApp::start().await;
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/famille-dupont.gw");
    let mut batch = interchange::gw::read_gw(&std::fs::read(path).unwrap());
    batch.apply_living_rule(2026);
    let report = database::import_batch(&app.pool, &batch, None, false, false).await.unwrap();
    assert_eq!((report.persons, report.families), (12, 4));

    let rel = "query($a: ID!, $b: ID!) { calculateRelationship(person1Id: $a, person2Id: $b) { label description degree kinship } }";
    let (jacques, marcel) = (app.person_id("Jacques").await, app.person_id("Marcel").await);
    let r = app.ok(rel, json!({"a": jacques, "b": marcel}), None).await;
    assert_eq!(r["calculateRelationship"]["label"], "arrière-grand-père");
    assert_eq!(r["calculateRelationship"]["description"], "Jacques Dupont est l'arrière-grand-père de Marcel Dupont");

    // Georges et Berthe, ses parents, sont cousins germains : Marcel a un
    // coefficient de consanguinité de 1/16.
    let (georges, berthe) = (app.person_id("Georges").await, app.person_id("Berthe").await);
    let r = app.ok(rel, json!({"a": georges, "b": berthe}), None).await;
    assert_eq!(r["calculateRelationship"]["label"], "cousin germain");
    assert_eq!(r["calculateRelationship"]["degree"], 4);
    assert_eq!(r["calculateRelationship"]["kinship"], 0.0625);
    let f = app.ok("query($id: ID!) { consanguinity(personId: $id) }", json!({"id": marcel}), None).await;
    assert_eq!(f["consanguinity"], 0.0625);

    // Implexe : Jacques et Marie apparaissent deux fois dans l'arbre de Marcel.
    let tree = app
        .ok("query($id: ID!) { pedigree(personId: $id, generations: 3) { sosa person { firstName } } }", json!({"id": marcel}), None)
        .await;
    let jacques_sosa: Vec<i64> = tree["pedigree"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["person"]["firstName"] == "Jacques")
        .map(|e| e["sosa"].as_i64().unwrap())
        .collect();
    assert_eq!(jacques_sosa, vec![8, 14]);
    let anc = app.ok("query($id: ID!) { ancestors(personId: $id, generations: 3) { firstName } }", json!({"id": marcel}), None).await;
    let names: Vec<&str> = anc["ancestors"].as_array().unwrap().iter().map(|a| a["firstName"].as_str().unwrap()).collect();
    assert_eq!(names.iter().filter(|n| **n == "Jacques").count(), 1, "ascendants dédoublonnés : {names:?}");

    // Protection des vivants : Simone (1935, pas de décès) est privée.
    let simone = app.person_id("Simone").await;
    let q = "query($id: ID!) { person(id: $id) { firstName } }";
    assert_eq!(app.ok(q, json!({"id": simone}), None).await["person"], Value::Null);

    // Export GEDCOM puis relecture : mêmes personnes (fiches publiques).
    let exported = database::export_batch(&app.pool, false).await.unwrap();
    let text = interchange::gedcom::write_gedcom(&exported, "test");
    let reread = interchange::gedcom::read_gedcom(text.as_bytes());
    assert_eq!(reread.persons.len(), 11, "Simone, privée, n'est pas exportée");
    assert!(reread.warnings.is_empty(), "{:?}", reread.warnings);

    app.cleanup().await;
}
