//! Liens de parenté par le sang, nommés en français.
//!
//! On cherche les ancêtres communs « les plus bas » de deux personnes A et B
//! (aucun de leurs enfants n'est lui-même ancêtre commun). Chacun donne un
//! lien caractérisé par deux distances : `d1` générations de A jusqu'à
//! l'ancêtre, `d2` de B jusqu'à l'ancêtre (0 si A ou B est lui-même
//! l'ancêtre). Un couple d'ancêtres communs aux mêmes distances forme un
//! seul lien ; un ancêtre seul, atteint par des enfants de deux unions
//! différentes, donne un demi-lien (demi-frère, demi-cousin…).
//!
//! Degré civil (droit français) : `d1 + d2`. Degré canonique : `max(d1, d2)`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::Hash;

use genealogy_types::Sex;

/// Père et mère connus.
pub type Parents<Id> = (Option<Id>, Option<Id>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationshipLink<Id> {
    /// Ancêtres communs à la jonction (un, ou un couple).
    pub ancestors: Vec<Id>,
    /// Générations de A jusqu'aux ancêtres communs.
    pub up_from_a: u32,
    /// Générations de B jusqu'aux ancêtres communs.
    pub up_from_b: u32,
    /// Les deux lignées descendent de l'ancêtre par deux unions différentes.
    pub half: bool,
}

impl<Id> RelationshipLink<Id> {
    pub fn civil_degree(&self) -> u32 {
        self.up_from_a + self.up_from_b
    }

    pub fn canonical_degree(&self) -> u32 {
        self.up_from_a.max(self.up_from_b)
    }
}

/// Distances minimales de `start` à chacun de ses ascendants (lui compris).
fn depths<Id: Copy + Eq + Hash>(start: Id, parents: &HashMap<Id, Parents<Id>>) -> Vec<(Id, u32)> {
    let mut seen: HashMap<Id, u32> = HashMap::from([(start, 0)]);
    let mut order = vec![(start, 0)];
    let mut queue = VecDeque::from([start]);
    while let Some(id) = queue.pop_front() {
        let depth = seen[&id];
        if let Some((father, mother)) = parents.get(&id) {
            for parent in [*father, *mother].into_iter().flatten() {
                if let std::collections::hash_map::Entry::Vacant(e) = seen.entry(parent) {
                    e.insert(depth + 1);
                    order.push((parent, depth + 1));
                    queue.push_back(parent);
                }
            }
        }
    }
    order
}

/// Liens de parenté entre `a` et `b`, du plus proche au plus éloigné
/// (`max_links` au plus). Vide s'il n'y a pas d'ancêtre commun connu.
pub fn find_links<Id: Copy + Eq + Hash>(
    a: Id,
    b: Id,
    parents: &HashMap<Id, Parents<Id>>,
    max_links: usize,
) -> Vec<RelationshipLink<Id>> {
    if a == b {
        return Vec::new();
    }
    let from_a = depths(a, parents);
    let from_b: HashMap<Id, u32> = depths(b, parents).into_iter().collect();
    let depth_a: HashMap<Id, u32> = from_a.iter().copied().collect();

    // Ancêtres communs, dans l'ordre de découverte depuis A (déterministe).
    let common: Vec<(Id, u32, u32)> = from_a
        .iter()
        .filter_map(|(id, d1)| from_b.get(id).map(|d2| (*id, *d1, *d2)))
        .collect();
    let common_set: HashSet<Id> = common.iter().map(|(id, _, _)| *id).collect();

    // Un ancêtre commun dont un enfant est aussi ancêtre commun n'est pas
    // une jonction : le lien passe par cet enfant.
    let mut has_common_child: HashSet<Id> = HashSet::new();
    for id in &common_set {
        if let Some((father, mother)) = parents.get(id) {
            for parent in [*father, *mother].into_iter().flatten() {
                has_common_child.insert(parent);
            }
        }
    }
    let lowest: Vec<(Id, u32, u32)> = common
        .into_iter()
        .filter(|(id, _, _)| !has_common_child.contains(id))
        .collect();

    // Enfants de l'ancêtre `c` sur une lignée (ascendants de la personne,
    // à la profondeur juste en dessous), avec leur autre parent.
    let co_parents = |c: Id, depth_map: &dyn Fn(&Id) -> Option<u32>, d: u32| -> Vec<Option<Id>> {
        let mut result = Vec::new();
        for (child, (father, mother)) in parents {
            if depth_map(child) == Some(d - 1) {
                if *father == Some(c) {
                    result.push(*mother);
                } else if *mother == Some(c) {
                    result.push(*father);
                }
            }
        }
        result
    };

    let mut used: HashSet<Id> = HashSet::new();
    let mut links = Vec::new();
    for (c, d1, d2) in &lowest {
        if used.contains(c) {
            continue;
        }
        used.insert(*c);
        if *d1 == 0 || *d2 == 0 {
            links.push(RelationshipLink {
                ancestors: vec![*c],
                up_from_a: *d1,
                up_from_b: *d2,
                half: false,
            });
            continue;
        }
        let side_a = co_parents(*c, &|id| depth_a.get(id).copied(), *d1);
        let side_b = co_parents(*c, &|id| from_b.get(id).copied(), *d2);
        // Conjoint commun aux deux lignées : le couple forme la jonction.
        let spouse = side_a
            .iter()
            .flatten()
            .find(|s| side_b.contains(&Some(**s)) && lowest.iter().any(|(id, x, y)| id == *s && x == d1 && y == d2))
            .copied();
        let mut ancestors = vec![*c];
        if let Some(s) = spouse {
            used.insert(s);
            ancestors.push(s);
        }
        // Demi-lien : chaque lignée passe par une union connue, et aucune
        // union n'est commune aux deux.
        let half = spouse.is_none()
            && !side_a.is_empty()
            && !side_b.is_empty()
            && side_a.iter().all(Option::is_some)
            && side_b.iter().all(Option::is_some)
            && side_a.iter().all(|x| !side_b.contains(x));
        links.push(RelationshipLink {
            ancestors,
            up_from_a: *d1,
            up_from_b: *d2,
            half,
        });
    }
    links.sort_by_key(|l| (l.civil_degree(), l.up_from_a));
    links.truncate(max_links);
    links
}

fn g(sex: Sex, male: &str, female: &str, unknown: &str) -> String {
    match sex {
        Sex::Male => male,
        Sex::Female => female,
        Sex::Unknown => unknown,
    }
    .to_string()
}

fn arrieres(n: u32) -> String {
    "arrière-".repeat(n as usize)
}

/// Ascendant de A à `n` générations : père, grand-père, arrière-grand-père…
fn ascendant(n: u32, sex: Sex) -> String {
    match n {
        1 => g(sex, "père", "mère", "parent"),
        2..=5 => format!(
            "{}{}",
            arrieres(n - 2),
            g(sex, "grand-père", "grand-mère", "grand-parent")
        ),
        _ => format!("{} à la {n}e génération", g(sex, "ascendant", "ascendante", "ascendant")),
    }
}

/// Descendant de A à `n` générations : fils, petit-fils, arrière-petit-fils…
fn descendant(n: u32, sex: Sex) -> String {
    match n {
        1 => g(sex, "fils", "fille", "enfant"),
        2..=5 => format!(
            "{}{}",
            arrieres(n - 2),
            g(sex, "petit-fils", "petite-fille", "petit-enfant")
        ),
        _ => format!("{} à la {n}e génération", g(sex, "descendant", "descendante", "descendant")),
    }
}

/// Cousins de même génération (`n` ≥ 2 générations jusqu'à l'ancêtre).
fn cousin(n: u32, sex: Sex) -> String {
    match n {
        2 => g(sex, "cousin germain", "cousine germaine", "cousin ou cousine germain(e)"),
        3 => g(sex, "cousin issu de germain", "cousine issue de germain", "cousin(e) issu(e) de germain"),
        4 => g(
            sex,
            "cousin issu d'issu de germain",
            "cousine issue d'issu de germain",
            "cousin(e) issu(e) d'issu de germain",
        ),
        _ => format!("{} au {n}e degré canonique", g(sex, "cousin", "cousine", "cousin(e)")),
    }
}

/// Nom de la parenté de A envers B (« grand-père », « cousine germaine »,
/// « demi-frère », « cousin germain d'un parent »…).
pub fn label<Id>(link: &RelationshipLink<Id>, sex_a: Sex) -> String {
    let (d1, d2) = (link.up_from_a, link.up_from_b);
    let demi = if link.half { "demi-" } else { "" };
    match (d1, d2) {
        (0, 0) => "même personne".into(),
        (0, n) => ascendant(n, sex_a),
        (n, 0) => descendant(n, sex_a),
        (1, 1) => format!("{demi}{}", g(sex_a, "frère", "sœur", "frère ou sœur")),
        (1, k) => {
            let base = g(sex_a, "oncle", "tante", "oncle ou tante");
            let prefix = match k {
                2 => String::new(),
                _ => format!("{}grand-", arrieres(k - 3)),
            };
            format!("{demi}{prefix}{base}")
        }
        (k, 1) => {
            let prefix = match k {
                2 => String::new(),
                _ => format!("{}{}", arrieres(k - 3), g(sex_a, "petit-", "petite-", "petit(e)-")),
            };
            format!("{demi}{prefix}{}", g(sex_a, "neveu", "nièce", "neveu ou nièce"))
        }
        (a, b) if a == b => format!("{demi}{}", cousin(a, sex_a)),
        (a, b) if a < b => format!(
            "{demi}{} d'un {}",
            cousin(a, sex_a),
            ascendant(b - a, Sex::Unknown)
        ),
        (a, b) => format!(
            "{demi}{} d'un(e) {}",
            descendant(a - b, sex_a),
            cousin(b, Sex::Unknown)
        ),
    }
}

fn starts_with_vowel(text: &str) -> bool {
    text.chars()
        .next()
        .map(|c| "aeiouyàâäéèêëîïôöùûüAEIOUYÀÂÄÉÈÊËÎÏÔÖÙÛÜ".contains(c))
        .unwrap_or(false)
}

/// Phrase complète : « Louis Martin est le grand-père d'Emma Martin ».
pub fn sentence(a_name: &str, b_name: &str, label: &str, sex_a: Sex) -> String {
    let article = if starts_with_vowel(label) {
        "l'".to_string()
    } else {
        match sex_a {
            Sex::Female => "la ".to_string(),
            _ => "le ".to_string(),
        }
    };
    let de = if starts_with_vowel(b_name) { "d'" } else { "de " };
    format!("{a_name} est {article}{label} {de}{b_name}")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Arbre de test : identifiants entiers, parents (père, mère).
    struct Tree(HashMap<u32, Parents<u32>>);

    impl Tree {
        fn new() -> Self {
            Self(HashMap::new())
        }
        fn child(mut self, child: u32, father: u32, mother: u32) -> Self {
            self.0.insert(child, (Some(father), Some(mother)));
            self
        }
        fn only_father(mut self, child: u32, father: u32) -> Self {
            self.0.insert(child, (Some(father), None));
            self
        }
        fn first(&self, a: u32, b: u32) -> RelationshipLink<u32> {
            find_links(a, b, &self.0, 5).into_iter().next().expect("lien attendu")
        }
        fn name(&self, a: u32, b: u32, sex: Sex) -> String {
            label(&self.first(a, b), sex)
        }
    }

    /// 1 × 2 → 3 (fils), 4 (fille) ; 3 × 10 → 5 ; 4 × 11 → 6 ;
    /// 5 × 12 → 7 ; 6 × 13 → 8.
    fn famille() -> Tree {
        Tree::new()
            .child(3, 1, 2)
            .child(4, 1, 2)
            .child(5, 3, 10)
            .child(6, 11, 4)
            .child(7, 5, 12)
            .child(8, 13, 6)
    }

    #[test]
    fn ligne_directe() {
        let t = famille();
        assert_eq!(t.name(1, 3, Sex::Male), "père");
        assert_eq!(t.name(2, 5, Sex::Female), "grand-mère");
        assert_eq!(t.name(1, 7, Sex::Male), "arrière-grand-père");
        assert_eq!(t.name(7, 1, Sex::Unknown), "arrière-petit-enfant");
        assert_eq!(t.name(3, 1, Sex::Male), "fils");
        let link = t.first(1, 7);
        assert_eq!((link.up_from_a, link.up_from_b, link.civil_degree()), (0, 3, 3));
    }

    #[test]
    fn freres_et_soeurs() {
        let t = famille();
        assert_eq!(t.name(3, 4, Sex::Male), "frère");
        assert_eq!(t.name(4, 3, Sex::Female), "sœur");
        let link = t.first(3, 4);
        assert_eq!(link.ancestors.len(), 2, "le couple forme la jonction");
        assert_eq!((link.civil_degree(), link.canonical_degree()), (2, 1));
    }

    #[test]
    fn oncles_neveux_cousins() {
        let t = famille();
        assert_eq!(t.name(3, 6, Sex::Male), "oncle");
        assert_eq!(t.name(4, 7, Sex::Female), "grand-tante");
        assert_eq!(t.name(6, 3, Sex::Female), "nièce");
        assert_eq!(t.name(7, 4, Sex::Male), "petit-neveu");
        assert_eq!(t.name(5, 6, Sex::Male), "cousin germain");
        assert_eq!(t.name(6, 5, Sex::Female), "cousine germaine");
        assert_eq!(t.name(7, 8, Sex::Female), "cousine issue de germain");
        assert_eq!(t.first(5, 6).civil_degree(), 4);
    }

    #[test]
    fn generations_decalees() {
        let t = famille();
        // 5 est cousin germain de 6, parent de 8.
        assert_eq!(t.name(5, 8, Sex::Male), "cousin germain d'un parent");
        assert_eq!(t.name(8, 5, Sex::Female), "fille d'un(e) cousin ou cousine germain(e)");
    }

    #[test]
    fn demi_freres() {
        // 1 a deux enfants de deux mères différentes (2 et 9).
        let t = Tree::new().child(3, 1, 2).child(4, 1, 9).child(5, 3, 20).child(6, 4, 21);
        let link = t.first(3, 4);
        assert!(link.half);
        assert_eq!(link.ancestors, vec![1]);
        assert_eq!(label(&link, Sex::Female), "demi-sœur");
        assert_eq!(t.name(5, 6, Sex::Male), "demi-cousin germain");
    }

    #[test]
    fn mere_inconnue_pas_de_demi_lien_suppose() {
        let t = Tree::new().only_father(3, 1).only_father(4, 1);
        assert_eq!(t.name(3, 4, Sex::Male), "frère");
    }

    #[test]
    fn implexe_plusieurs_liens() {
        // 5 et 6 sont cousins germains par leurs pères (frères 3 et 4, enfants
        // de 1 × 2) ET par leurs mères (sœurs 30 et 40, enfants de 31 × 32) :
        // doubles cousins germains, deux liens.
        let t = Tree::new()
            .child(3, 1, 2)
            .child(4, 1, 2)
            .child(30, 31, 32)
            .child(40, 31, 32)
            .child(5, 3, 30)
            .child(6, 4, 40);
        let links = find_links(5, 6, &t.0, 5);
        assert_eq!(links.len(), 2);
        assert!(links.iter().all(|l| l.up_from_a == 2 && l.up_from_b == 2 && !l.half));
    }

    #[test]
    fn sans_ancetre_commun() {
        let t = famille();
        assert!(find_links(10, 11, &t.0, 5).is_empty());
        assert!(find_links(3, 3, &t.0, 5).is_empty());
    }

    #[test]
    fn cycle_dans_les_donnees_ne_boucle_pas() {
        let mut t = Tree::new().child(2, 1, 9);
        t.0.insert(1, (Some(2), None)); // 1 est à la fois parent et enfant de 2
        let _ = find_links(1, 2, &t.0, 5);
    }

    #[test]
    fn phrases() {
        assert_eq!(
            sentence("Louis Martin", "Emma Martin", "arrière-grand-père", Sex::Male),
            "Louis Martin est l'arrière-grand-père d'Emma Martin"
        );
        assert_eq!(
            sentence("Léa Martin", "Hugo Martin", "cousine germaine", Sex::Female),
            "Léa Martin est la cousine germaine de Hugo Martin"
        );
        assert_eq!(
            sentence("Paul", "Claire", "oncle", Sex::Male),
            "Paul est l'oncle de Claire"
        );
    }

    #[test]
    fn eloignement() {
        let link = RelationshipLink {
            ancestors: vec![1],
            up_from_a: 7,
            up_from_b: 7,
            half: false,
        };
        assert_eq!(label(&link, Sex::Male), "cousin au 7e degré canonique");
        let up = RelationshipLink {
            ancestors: vec![1],
            up_from_a: 0,
            up_from_b: 9,
            half: false,
        };
        assert_eq!(label(&up, Sex::Female), "ascendante à la 9e génération");
    }
}
