# Roglo.eu • Architecture GeneWeb Rust

Ce dépôt contient la refonte complète de GeneWeb en Rust. L'objectif est de proposer une pile moderne (API GraphQL + services spécialisés) capable d'alimenter un nouveau roglo.eu.

## 🧱 Organisation du workspace

```
.
├── Cargo.toml / Cargo.lock   # workspace Rust
├── rust-toolchain.toml       # toolchain épinglée (nightly-2025-12-08)
├── crates/                   # backend (11 crates)
├── frontend/                 # portail admin React + Vite
└── .github/workflows/ci.yml  # CI Rust + frontend
```

Workspace Cargo (`Cargo.toml` racine) → 11 crates principales :

| Crate | Rôle |
| --- | --- |
| `genealogy-types` | Types métiers (personnes, familles, événements, permissions…). |
| `genealogy-core` | Algorithmes : consanguinité (Meuwissen et Luo), coefficient de parenté, liens de parenté nommés en français. |
| `sosa` | Numérotation de Sosa-Stradonitz (implexe, cycles, débordement gérés). |
| `auth` | Mots de passe (Argon2id), jetons de session, règles d'accès (sans E/S). |
| `database` | PostgreSQL (données et graphe de parenté en requêtes récursives) et Redis ; dépôts, import/export, migrations embarquées. |
| `interchange` | Formats d’échange sans E/S : GEDCOM 5.5.1 (lecture, écriture) et GeneWeb `.gw` (lecture). |
| `server` | API publique (Axum + async-graphql) + endpoints REST. |
| `admin-portal` | Point d'entrée pour un futur panneau d’admin. |
| `cli-tools` | CLI : migrations, comptes wizards, import GEDCOM et `.gw`, export GEDCOM. |
| `plugins` | Contrats du système de plugins. |
| `utils` | Initialisation du tracing & helpers partagés. |

## 🗄️ Stockage & accès aux données

- **PostgreSQL** : seule source de vérité. Tables `persons`, `families`, `family_children`, `events`, `places`, `sources`, `event_sources`, `wizards`, `privacy_logs`. Le graphe de parenté est la vue `parent_links` (enfant → père, mère), parcourue par des requêtes récursives (`WITH RECURSIVE … UNION`) : implexe dédoublonné, pas de boucle sur un cycle, index suivis à chaque pas.
- **Redis** (7.0 ou plus) : cache objet (`person:{uuid}`, TTL 1h), sessions des wizards et compteurs de limitation de débit.

Comme dans GeneWeb, une personne a au plus une famille de parents (index unique).

Neo4j a été retiré : la double écriture PostgreSQL + Neo4j obligeait à synchroniser deux bases sans transaction commune. Les données Neo4j existantes ne sont plus utilisées.

## 🗄️ Migrations

Les migrations (`crates/database/migrations/`) sont embarquées dans les binaires :

```bash
export DATABASE_URL=postgres://user:pass@hôte:5432/geneweb
cargo run -p cli-tools -- migrate
```

1. `001_initial_schema.sql` : schéma de base ;
2. `002_dated_events.sql` : dates partielles ou approximatives, une naissance et un décès par personne, un mariage par famille, ordre des sources ;
3. `003_places.sql` : lieux identifiés (homonymes autorisés), coordonnées validées ;
4. `004_parent_links.sql` : une famille de parents par personne, vue `parent_links` ;
5. `005_parent_links_indexed.sql` : vue réécrite pour suivre les index (requêtes récursives 7 fois plus rapides).

`migrate` tient un journal (`_sqlx_migrations`) : à utiliser sur une base vide ou déjà migrée par cet outil.

## 🌐 Serveur HTTP / GraphQL

Crate `server` :

- Axum 0.8 + `tower-http` (CORS, délai maximal, taille de corps).
- GraphQL via `async-graphql` 7.
- Résolveurs exposés : `person` (avec `birth` / `death`), `searchPersons`, `ancestors`, `pedigree` (arbre Sosa, 8 générations au plus), `family` (parents, unions avec `marriage`, fratrie), `places` (index des lieux), `place` (fiche d’un lieu), `geocoderEnabled`, `consanguinity`, `calculateRelationship`.
- Les types GraphQL (`PersonPayload`, `SexGql`, `RelationshipPayload`) encapsulent les entités métiers pour éviter de coupler `genealogy-types` à GraphQL.
- REST de compat’ : `GET /api/persons/{id}`, `GET /api/search`.
- Authentification : `POST /api/auth/login`, `POST /api/auth/logout`, `GET /api/auth/me`.
- POST `/api/graphql` accepte toutes les requêtes ; GET seulement les lectures (une mutation en GET est refusée). `/playground` expose l’UI Playground (désactivable).
- Mutations disponibles : `createPerson`, `updatePerson`, `setPersonPrivacy`, `createFamily`, `updateFamily`,
  `addFamilyChild`, `removeFamilyChild`, `setFamilyPrivacy`, `addFamilyEvent`, `setPersonEvent`, `clearPersonEvent`,
  `setMarriage`, `clearMarriage`, `createPlace`, `updatePlace`, `mergePlaces`, `geocodePlace`.

### Naissances, mariages et décès

Chaque personne expose `birth` et `death`, chaque union (`family { unions }`) son `marriage`, avec une date, un lieu, des notes et des sources. Les naissances et décès d’une liste de personnes sont chargés en une seule fois (DataLoader).

```graphql
mutation {
  setPersonEvent(personId: "…", kind: BIRTH, input: {
    date: "vers 1850"
    place: "Lyon, Rhône"
    sources: [{ title: "Registre paroissial", publicationInfo: "BMS 1850, f° 12", repository: "AD du Rhône" }]
  }) { date { display phrase } place }
}
```

La date se saisit en texte libre, en français :

| Saisie | Affichage |
| --- | --- |
| `12/03/1850`, `1850-03-12`, `12 mars 1850` | 12 mars 1850 |
| `03/1850`, `mars 1850` | mars 1850 |
| `1850` | 1850 |
| `vers 1850`, `~1850`, `env. 1850` | vers 1850 |
| `avant 1900`, `<1900` / `après 1900`, `>1900` | avant 1900 / après 1900 |
| `entre 1850 et 1852`, `1850..1852` | entre 1850 et 1852 |

Une date impossible (31 février) ou non reconnue est refusée avec un message explicite. Les lieux sont partagés (« Lyon » et « lyon » désignent le même) ; les sources envoyées remplacent celles de l’événement. Ces mutations sont réservées aux wizards rédacteurs, et l’auteur de chaque modification est enregistré.

### Lieux

Chaque lieu est une entité avec son propre identifiant : deux communes homonymes (« Saint-Martin ») coexistent sans être confondues. Un lieu porte un nom affiché, ses composantes (lieu-dit, commune, département, région, pays), des coordonnées WGS 84 en degrés décimaux (validées : latitude dans [-90, 90], longitude dans [-180, 180], toujours par paire), l’origine de ces coordonnées (saisie manuelle ou OpenStreetMap), une référence OpenStreetMap et des notes.

- **Désigner un lieu dans un événement** : `placeId` (recommandé) ou `place` (nom). Un nom connu d’un seul lieu le désigne, un nom inconnu crée un lieu, un nom porté par plusieurs lieux est refusé (« choisissez-le dans la liste »).
- **Index** : `places(search, limit, offset)` liste les lieux par ordre alphabétique avec le nombre de naissances, mariages et décès. Un visiteur ne voit que les lieux portant au moins un événement visible (personne publique, ou mariage d’une famille publique dont un conjoint est public) ; les wizards voient tous les lieux.
- **Fiche** : `place(id, eventLimit)` donne les coordonnées, les compteurs et la chronologie des événements avec les personnes visibles.
- **Édition** (rédacteurs) : `createPlace`, `updatePlace`, `mergePlaces(sourceId, targetId)` pour fusionner un doublon (ses événements passent au lieu conservé).
- **Géocodage** (rédacteurs, optionnel) : `geocodePlace(query)` interroge un service compatible Nominatim et propose jusqu’à 5 lieux avec coordonnées (7 décimales) et composantes. Seul le texte recherché est envoyé ; le serveur respecte la politique du service public (User-Agent identifiant l’application, une requête par seconde au plus).

Dans l’interface, la page **Lieux** (`#/lieux`) affiche l’index avec une carte OpenStreetMap, et chaque lieu a sa fiche (`#/lieu/<id>`) : carte, coordonnées, lien vers openstreetmap.org, chronologie, et pour les rédacteurs, modification, recherche de coordonnées et fusion.

L’exécutable écoute sur `0.0.0.0:3000` et lit `DATABASE_URL` et `REDIS_URL`.

## 🎯 Intégration frontend GraphQL

- **Endpoint unique** : `https://<host>/api/graphql`, en POST (payload JSON) ou en GET (query string, lectures seulement).
- **Playground** : `https://<host>/playground` pour explorer le schéma et générer les requêtes côté product/dev.
- **CORS** : fermé par défaut ; le frontend passe par un proxy (même origine). Pour une autre origine, la déclarer dans `CORS_ALLOWED_ORIGINS` et appeler l’API avec `credentials: "include"`.

## 🔐 Sécurité

### Comptes et sessions

Les administrateurs (« wizards ») sont créés en ligne de commande ; il n’existe pas d’inscription publique.

```bash
# Premier administrateur (mot de passe d'au moins 12 caractères)
WIZARD_PASSWORD='…' cargo run -p cli-tools -- create-wizard alice alice@example.org --admin

# Wizard en lecture seule, ou rédacteur
cargo run -p cli-tools -- create-wizard bob bob@example.org --permissions ReadAll
cargo run -p cli-tools -- create-wizard carol carol@example.org --permissions WriteAll

# Changer un mot de passe
cargo run -p cli-tools -- set-password alice
```

Sans `WIZARD_PASSWORD`, le mot de passe est lu sur la première ligne de l’entrée standard.

- Mots de passe hachés en **Argon2id**. Un identifiant inconnu coûte le même temps qu’un mauvais mot de passe, avec le même message (pas d’énumération des comptes).
- Session : jeton aléatoire de 256 bits dans un cookie `HttpOnly; SameSite=Strict; Secure`. Seule son empreinte SHA-256 est stockée dans Redis. Nouveau jeton à chaque connexion ; la déconnexion le révoque.
- L’auteur d’une modification (`updated_by`, journal `privacy_logs`) est le wizard de la session. Le client ne peut plus le fournir.

### Droits

| Qui | Fiches publiques | Fiches privées | Modifier |
| --- | :---: | :---: | :---: |
| Visiteur anonyme | ✅ | ❌ | ❌ |
| Wizard `ReadAll` (ou `DeleteAll`) | ✅ | ✅ | ❌ |
| Wizard `WriteAll` | ✅ | ✅ | ✅ |
| Wizard administrateur | ✅ | ✅ | ✅ |

`WriteOwn` et `DeleteOwn` ne donnent encore aucun droit : la notion de propriétaire d’une fiche n’existe pas dans le modèle.

Pour qui ne peut pas lire les fiches privées, une fiche privée se comporte comme si elle n’existait pas, partout : `person` renvoie `null` ; `searchPersons`, `ancestors` et `/api/search` l’omettent ; `consanguinity`, `calculateRelationship` et `/api/persons/{id}` répondent « introuvable ». L’identifiant du wizard auteur (`updatedBy`) n’est montré qu’aux wizards.

### Limites

| Protection | Défaut | Variable |
| --- | --- | --- |
| Requêtes par minute et par IP (compteur Redis partagé) | 300 | `RATE_LIMIT_PER_MINUTE` (0 = désactivé) |
| Échecs de connexion avant verrouillage, par IP / par compte | 20 / 5 | `LOGIN_MAX_FAILURES_PER_IP`, `LOGIN_MAX_FAILURES_PER_USER` |
| Durée du verrouillage | 15 min | `LOGIN_LOCKOUT_SECONDS` |
| Profondeur / complexité GraphQL | 10 / 1000 | `GRAPHQL_MAX_DEPTH`, `GRAPHQL_MAX_COMPLEXITY` |
| Taille d’un corps de requête | 256 Kio | `MAX_BODY_BYTES` |
| Durée maximale d’une requête | 30 s | `REQUEST_TIMEOUT_SECONDS` |
| Durée de vie d’une session | 12 h | `SESSION_TTL_SECONDS` |

Coûts déclarés : `consanguinity` 200, `calculateRelationship` 100, `searchPersons` 10 + 50 × champs, `ancestors` 10 + 5 × générations × champs. `calculateRelationship` ne suit que les liens `CHILD_OF`, sur 40 niveaux au plus.

### Autres variables

- `COOKIE_SECURE` (défaut `true`) : à mettre à `false` seulement pour un développement en HTTP hors `localhost`.
- `TRUST_PROXY` (défaut `false`) : derrière un reverse proxy qui réécrit `X-Forwarded-For`, prend la dernière adresse de cet en-tête comme IP du client.
- `CORS_ALLOWED_ORIGINS` : origines autorisées, séparées par des virgules.
- `ENABLE_PLAYGROUND` (défaut `true`).
- `GEOCODER_URL` : service de géocodage compatible Nominatim (ex. `https://nominatim.openstreetmap.org`). Absent : géocodage désactivé.
- `GEOCODER_USER_AGENT` : identification de l’application auprès de ce service (obligatoire avec `GEOCODER_URL`, ex. `Roglo (contact@exemple.org)`).

Une valeur invalide empêche le serveur de démarrer.

### Si Redis est indisponible

Chaque appel Redis lié aux sessions ou aux compteurs est borné à 500 ms. Le site reste lisible pour tous, comme pour un visiteur anonyme ; la limitation de débit est suspendue et les connexions échouent avec une erreur 503.

## 🖥️ Portail admin frontend

- Application React + TypeScript (Vite) dans `frontend/`.  
- `cd frontend && npm ci && npm run dev` lance le serveur de dev (port 5173) avec proxy vers `localhost:3000`.  
- `npm run build` produit un bundle prêt à être servi par un CDN ou un reverse proxy simple.  
- Variables optionnelles `VITE_GRAPHQL_URL` (défaut `/api/graphql`) et `VITE_AUTH_URL` (défaut `/api/auth`) pour cibler une API distante (l’origine doit alors figurer dans `CORS_ALLOWED_ORIGINS`).
- Interface publique et d’administration, au design épuré (typographie système, barre translucide, mode sombre automatique, adaptée au mobile) :
  - **Accueil / recherche** par nom et prénom (début de nom accepté), résultats avec années et lieu de naissance ; recherche rapide dans la barre de navigation (« Nom Prénom »).
  - **Fiche personne** (`#/personne/<id>/arbre|famille|analyses`) :
    - *Événements* (onglet par défaut) : naissance, mariages et décès en frise chronologique, avec lieux, notes et sources ; ajout et modification pour les rédacteurs ;
    - *Arbre* : arbre ascendant horizontal numéroté selon Sosa, sur 2 à 4 générations, avec les années de naissance et de décès, implexe visible, cases « Père / Mère inconnu(e) » ;
    - *Famille* : parents, unions (conjoint et enfants), frères et sœurs ;
    - *Analyses* : consanguinité avec jauge et repères, lien de parenté avec une personne choisie par son nom.
  - **Connexion des wizards** dans une fenêtre dédiée ; interrupteur « Fiche publique » pour les rédacteurs.

### Exemple de requête (fetch)

```ts
async function loadPerson(personId: string) {
  const query = `
    query ($id: ID!) {
      person(id: $id) {
        id
        firstName
        surname
        public
      }
    }
  `;

  const res = await fetch("/api/graphql", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ query, variables: { id: personId } }),
  });

  return (await res.json()).data.person;
}
```

### Exemple de mutation privacy

Réservée à un wizard connecté avec le droit d’écriture (cookie de session envoyé avec la requête) ; l’auteur enregistré est celui de la session.

```graphql
mutation TogglePrivacy($id: ID!, $public: Boolean!) {
  setPersonPrivacy(id: $id, public: $public) {
    id
    public
  }
}
```

Les mêmes endpoints peuvent alimenter un client React Query/Apollo ou un kit Svelte ; aucune route supplémentaire n’est nécessaire côté frontend.

## ⚙️ Algorithmes

- **Consanguinité** (`genealogy_core::fast_inbreeding`) : algorithme de Meuwissen et Luo (1992), mémoire linéaire en la taille de l’ascendance. Sur une ascendance synthétique très entremêlée de 19 000 ancêtres : 0,39 s et 37 Mo (contre 79 s et 5,3 Go pour la récursion de Malécot, gardée dans `kinship` comme référence de test). Un budget d’opérations et deux calculs lourds simultanés au plus protègent le serveur.
- **Liens de parenté** (`genealogy_core::relationship`) : ancêtres communs les plus proches, nom français accordé au sexe (« arrière-grand-père », « grand-tante », « cousine issue de germain », « demi-frère », « cousin germain d’un parent »…), degrés civil et canonique, plusieurs liens en cas d’implexe. Liens par le sang uniquement (pas encore d’alliances : beau-frère, etc.).
- **Sosa** (crate `sosa`) : tous les numéros d’un ancêtre présent plusieurs fois, profondeur bornée.
- **Dates** (`genealogy_types::dates`) : dates partielles et approximatives, saisie et affichage en français, calendrier grégorien.

## 🧰 Outils complémentaires

- `cli-tools` : `migrate`, `ping-db`, `seed-person`, `create-wizard` et `set-password` (voir 🔐 Sécurité), `import-gedcom`, `import-gw`, `export-gedcom` (voir ci-dessous).
- `plugins` : enregistreur minimal pour des plugins analytiques (retour JSON).

## 📥 Import et export

```bash
# Essai : lit le fichier, exécute l'import puis l'annule, affiche le rapport
cargo run --release -p cli-tools -- import-gw roglo.gw --dry-run
cargo run --release -p cli-tools -- import-gw roglo.gw
cargo run --release -p cli-tools -- import-gedcom arbre.ged
cargo run --release -p cli-tools -- export-gedcom export.ged [--include-private]
```

- **GEDCOM 5.5.1** : encodages UTF-8, UTF-16, ANSEL et Windows-1252 ; noms (`GIVN`, `SURN`, `SPFX`, `NICK`), sexe, naissance (à défaut baptême), décès (à défaut inhumation), mariage, dates `ABT`/`BEF`/`AFT`/`BET…AND`/`FROM…TO`/`INT` et double datation, lieux avec `MAP`/`LATI`/`LONG`, sources (`TITL`, `AUTH`, `PUBL`, `REPO`, citation `PAGE`), notes partagées, `RESN`.
- **GeneWeb `.gw`** : lignes `fam` (couple, mariage, informations personnelles), enfants `beg`…`end`, dates `~ ? < > .. |`, lieux et sources (`#bp`, `#bs`, `#dp`, `#mp`…), `#apriv`/`#apubl`, `src`, `comm`, `cbp`, `csrc`, blocs `notes`, `pevt`, `fevt`. Encodage UTF-8 ou ISO-8859-1.
- Ce qui n’est pas repris (titres, alias, témoins, relations, calendriers julien/républicain/hébraïque, pages wiki) est signalé dans le rapport avec le numéro de ligne ; une date non convertie est conservée dans les notes de l’événement.
- **Protection des vivants** : une personne sans décès connu dont la naissance estimée date de moins de 100 ans (ou est inconnue) est importée en fiche privée (`--no-living-rule` pour désactiver). Une confidentialité explicite du fichier est respectée.
- L’import tient en une transaction (tout ou rien), par lots (`UNNEST`) : 100 000 personnes en 10 s. Il refuse une base non vide (`--allow-nonempty` pour forcer : il crée toujours de nouvelles fiches, sans fusion).
- Fichiers d’exemple : `examples/famille-dupont.gw` et `examples/famille-dupont.ged`.

## 🧩 Plugins

- Contrat `GenealogyPlugin` avec métadonnées (`name`, `version`, `capabilities`) et exécution par capacité (`PersonInsights`, `FamilyInsights`, `Export(label)`).
- `PluginInvocation::for_person` / `for_family` facilitent la création de contextes d’exécution.
- `PluginRegistry` expose `register`, `available` (pour afficher la marketplace) et `run(capability, invocation)` qui agrège les réponses enrichies de métadonnées.

Exemple minimal :

```rust
use plugins::{GenealogyPlugin, PluginCapability, PluginInvocation, PluginMetadata, PluginRegistry, PluginResult};

struct TitleScanner {
    meta: PluginMetadata,
}

impl GenealogyPlugin for TitleScanner {
    fn metadata(&self) -> &PluginMetadata {
        &self.meta
    }

    fn capabilities(&self) -> &[PluginCapability] {
        &[PluginCapability::PersonInsights]
    }

    fn run(&self, _: &PluginCapability, invocation: &PluginInvocation<'_>) -> anyhow::Result<PluginResult> {
        let titles = match invocation.scope {
            plugins::PluginScope::Person(person) => person.titles.len(),
            _ => 0,
        };
        Ok(PluginResult {
            result: serde_json::json!({ "title_count": titles }),
            warnings: vec![],
        })
    }
}

let mut registry = PluginRegistry::new();
registry.register(TitleScanner { meta: /* ... */ });
```

## 🚀 Stack technologique

- **Langage** : Rust (toolchain épinglée dans `rust-toolchain.toml`, crates en édition 2021).
- **Runtime async** : Tokio.
- **Base relationnelle** : PostgreSQL + SQLx.
- **Graphe de parenté** : vue PostgreSQL et requêtes récursives.
- **Cache** : Redis (`redis` + connection manager async).
- **API** : Axum, async-graphql, Tower HTTP, serde/serde_json.
- **Tracing** : `tracing` + `tracing-subscriber` (init dans `utils`).
- **CI** : GitHub Actions (`.github/workflows/ci.yml`) : `cargo check`, tests unitaires et tests d’intégration de l’API (services PostgreSQL 16 et Redis 7), puis `npm ci` + `npm run build` dans `frontend/`.

## ▶️ Vérifier / développer

```bash
# rustup sélectionne automatiquement la toolchain de rust-toolchain.toml
cargo check --workspace
cargo test --workspace

# Tests d'intégration de l'API (chaque test crée puis supprime sa base)
TEST_DATABASE_URL=postgres://postgres:postgres@localhost:5432/postgres \
TEST_REDIS_URL=redis://127.0.0.1:6379 \
cargo test -p server --test api -- --include-ignored

# Lancer l’API
cargo run -p cli-tools -- migrate
cargo run -p server

# Frontend
cd frontend && npm ci && npm run dev
```

Prochaines étapes possibles :
- Précalcul hors ligne de la consanguinité de toute la base (comme l’outil `consang` de GeneWeb), pour les ascendances qui dépassent le budget du calcul en direct.
- Liens par alliance (beau-frère, belle-mère…) et calendriers julien et républicain.
- Import incrémental (mise à jour d’une base existante sans doublons).
- Étendre le système de plugins (chargement dynamique, sandbox WASM).

## ⚠️ Compatibilité Rust 2024

`cargo check` signale actuellement des avertissements « future-incompatible » issus de `redis 0.24` et `sqlx-postgres 0.7`. Ces versions s’appuient encore sur des comportements de fallback (`never type`) qui deviendront des erreurs une fois l’édition 2024 stabilisée (prévue Rust 1.85+).  

Plan d’action :

1. Continuer à compiler avec `cargo check --future-incompat-report` pour surveiller l’état exact des dépendances.  
2. Préparer un bump vers `redis 1.0` et `sqlx 0.8` dès leur adoption officielle (elles embarquent déjà les correctifs 2024).  
3. La CI (GitHub Actions) exécute `cargo check --future-incompat-report` pour anticiper toute régression.
