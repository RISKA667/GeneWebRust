//! Modèle intermédiaire commun aux formats d'échange : ce que l'on sait lire
//! d'un fichier, avant toute écriture en base.

use std::collections::HashMap;

use genealogy_types::dates::GenealogicalDate;
use genealogy_types::Sex;

/// Lieu tel que nommé dans le fichier, avec ses coordonnées éventuelles.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaceRec {
    pub name: String,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
}

impl PlaceRec {
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            latitude: None,
            longitude: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SourceRec {
    pub title: String,
    pub author: Option<String>,
    /// Référence précise : page, folio, numéro d'acte.
    pub publication_info: Option<String>,
    /// Lieu de conservation.
    pub repository: Option<String>,
    pub notes: Option<String>,
}

/// Événement (naissance, décès, mariage). Un événement sans date ni lieu
/// reste significatif : « décédé » sans plus de précision.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EventRec {
    pub date: Option<GenealogicalDate>,
    pub place: Option<PlaceRec>,
    pub notes: Option<String>,
    pub sources: Vec<SourceRec>,
}

impl EventRec {
    /// Ajoute un paragraphe aux notes.
    pub fn add_note(&mut self, note: impl Into<String>) {
        let note = note.into();
        self.notes = Some(match self.notes.take() {
            Some(existing) if !existing.is_empty() => format!("{existing}\n{note}"),
            _ => note,
        });
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PersonRec {
    /// Clé unique dans le fichier (xref GEDCOM, ou nom + occurrence .gw).
    pub key: String,
    pub first_name: String,
    pub surname: String,
    pub surname_prefix: Option<String>,
    pub nicknames: Vec<String>,
    pub sex: Sex,
    pub birth: Option<EventRec>,
    pub death: Option<EventRec>,
    pub notes: Option<String>,
    /// Confidentialité explicite dans le fichier (`RESN`, `#apriv`…).
    pub private: Option<bool>,
}

impl PersonRec {
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            first_name: String::new(),
            surname: String::new(),
            surname_prefix: None,
            nicknames: Vec::new(),
            sex: Sex::Unknown,
            birth: None,
            death: None,
            notes: None,
            private: None,
        }
    }

    pub fn add_note(&mut self, note: impl Into<String>) {
        let note = note.into();
        self.notes = Some(match self.notes.take() {
            Some(existing) if !existing.is_empty() => format!("{existing}\n{note}"),
            _ => note,
        });
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FamilyRec {
    pub key: String,
    pub father: Option<String>,
    pub mother: Option<String>,
    pub children: Vec<String>,
    pub marriage: Option<EventRec>,
    pub notes: Option<String>,
    pub private: Option<bool>,
}

/// Remarque d'import : ce qui a été ignoré ou interprété.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// Ligne du fichier (1 = première), 0 si non localisée.
    pub line: usize,
    pub message: String,
}

/// Contenu lu d'un fichier.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Batch {
    pub persons: Vec<PersonRec>,
    pub families: Vec<FamilyRec>,
    pub warnings: Vec<Warning>,
}

impl Batch {
    pub fn warn(&mut self, line: usize, message: impl Into<String>) {
        self.warnings.push(Warning {
            line,
            message: message.into(),
        });
    }

    /// Vérifie la cohérence interne : références vers des personnes
    /// connues, une seule famille de parents par personne. Les références
    /// cassées sont retirées avec un avertissement.
    pub fn check_references(&mut self) {
        let known: std::collections::HashSet<String> =
            self.persons.iter().map(|p| p.key.clone()).collect();
        let mut parents_family: HashMap<String, String> = HashMap::new();
        let mut warnings = Vec::new();
        for family in &mut self.families {
            for slot in [&mut family.father, &mut family.mother] {
                if let Some(key) = slot {
                    if !known.contains(key.as_str()) {
                        warnings.push(format!("famille {} : parent inconnu {key}, ignoré", family.key));
                        *slot = None;
                    }
                }
            }
            let mut kept = Vec::new();
            for child in family.children.drain(..) {
                if kept.contains(&child) {
                    // Doublon dans la même famille : ignoré sans bruit.
                } else if !known.contains(&child) {
                    warnings.push(format!("famille {} : enfant inconnu {child}, ignoré", family.key));
                } else if let Some(other) = parents_family.get(&child) {
                    warnings.push(format!(
                        "{child} est déjà enfant de la famille {other} : rattachement à {} ignoré \
                         (une seule famille de parents par personne)",
                        family.key
                    ));
                } else {
                    parents_family.insert(child.clone(), family.key.clone());
                    kept.push(child);
                }
            }
            family.children = kept;
        }
        for message in warnings {
            self.warn(0, message);
        }
    }

    /// Règle de protection des vivants : une personne sans décès connu est
    /// rendue privée si elle peut être vivante, c'est-à-dire si son année
    /// de naissance estimée est postérieure à `current_year - 100`, ou
    /// inconnue. Estimation, à défaut de naissance : naissance d'un enfant
    /// moins 20 ans, ou mariage moins 20 ans. Une confidentialité explicite
    /// dans le fichier est toujours respectée. Renvoie le nombre de
    /// personnes rendues privées par la règle.
    pub fn apply_living_rule(&mut self, current_year: i32) -> usize {
        let birth_year = |p: &PersonRec| p.birth.as_ref().and_then(|b| b.date).map(|d| d.year());
        let by_key: HashMap<&str, &PersonRec> =
            self.persons.iter().map(|p| (p.key.as_str(), p)).collect();
        let mut estimates: HashMap<String, i32> = HashMap::new();
        for family in &self.families {
            let child_year = family
                .children
                .iter()
                .filter_map(|c| by_key.get(c.as_str()).and_then(|p| birth_year(p)))
                .min();
            let marriage_year = family.marriage.as_ref().and_then(|m| m.date).map(|d| d.year());
            let estimate = [child_year, marriage_year].into_iter().flatten().min().map(|y| y - 20);
            if let Some(estimate) = estimate {
                for parent in [&family.father, &family.mother].into_iter().flatten() {
                    estimates
                        .entry(parent.clone())
                        .and_modify(|e| *e = (*e).min(estimate))
                        .or_insert(estimate);
                }
            }
        }
        let threshold = current_year - 100;
        let mut count = 0;
        for person in &mut self.persons {
            if person.private.is_some() || person.death.is_some() {
                continue;
            }
            let estimate = birth_year(person).or_else(|| estimates.get(&person.key).copied());
            if estimate.is_none_or(|year| year > threshold) {
                person.private = Some(true);
                count += 1;
            }
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use genealogy_types::dates::parse_date;

    fn person(key: &str, birth: Option<&str>, dead: bool) -> PersonRec {
        let mut p = PersonRec::new(key);
        p.birth = birth.map(|d| EventRec {
            date: Some(parse_date(d).unwrap()),
            ..Default::default()
        });
        if dead {
            p.death = Some(EventRec::default());
        }
        p
    }

    #[test]
    fn protection_des_vivants() {
        let mut batch = Batch {
            persons: vec![
                person("ancien", Some("1850"), false),
                person("recent", Some("1990"), false),
                person("decede", Some("1990"), true),
                person("inconnu", None, false),
                person("parent", None, false),
                person("enfant", Some("1880"), false),
            ],
            families: vec![FamilyRec {
                key: "F1".into(),
                father: Some("parent".into()),
                children: vec!["enfant".into()],
                ..Default::default()
            }],
            warnings: vec![],
        };
        batch.persons[3].private = None;
        let made_private = batch.apply_living_rule(2026);
        let private = |k: &str| batch.persons.iter().find(|p| p.key == k).unwrap().private;
        assert_eq!(private("ancien"), None, "né il y a plus de 100 ans");
        assert_eq!(private("recent"), Some(true));
        assert_eq!(private("decede"), None, "décès connu, même sans date");
        assert_eq!(private("inconnu"), Some(true), "aucune date : prudence");
        assert_eq!(private("parent"), None, "enfant né en 1880 : parent né vers 1860");
        assert_eq!(made_private, 2);
    }

    #[test]
    fn confidentialite_explicite_respectee() {
        let mut p = person("public_force", Some("2000"), false);
        p.private = Some(false);
        let mut batch = Batch {
            persons: vec![p],
            ..Default::default()
        };
        assert_eq!(batch.apply_living_rule(2026), 0);
        assert_eq!(batch.persons[0].private, Some(false));
    }

    #[test]
    fn references_verifiees() {
        let mut batch = Batch {
            persons: vec![PersonRec::new("a"), PersonRec::new("b"), PersonRec::new("c")],
            families: vec![
                FamilyRec {
                    key: "F1".into(),
                    father: Some("a".into()),
                    mother: Some("fantome".into()),
                    children: vec!["c".into(), "c".into(), "x".into()],
                    ..Default::default()
                },
                FamilyRec {
                    key: "F2".into(),
                    father: Some("b".into()),
                    children: vec!["c".into()],
                    ..Default::default()
                },
            ],
            warnings: vec![],
        };
        batch.check_references();
        assert_eq!(batch.families[0].mother, None);
        assert_eq!(batch.families[0].children, vec!["c".to_string()]);
        assert!(batch.families[1].children.is_empty(), "une seule famille de parents");
        assert_eq!(batch.warnings.len(), 3);
    }
}
