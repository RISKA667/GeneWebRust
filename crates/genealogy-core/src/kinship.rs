//! Calcul pur (sans base de données) des coefficients de parenté et de
//! consanguinité.
//!
//! On utilise la définition récursive de Malécot plutôt que l'énumération
//! des chemins de Wright : elle donne le même résultat, gère naturellement
//! l'implexe et les ancêtres eux-mêmes consanguins, et ne nécessite pas de
//! vérifier que les chemins sont disjoints.
//!
//! - `F(x) = φ(père(x), mère(x))` (0 si un parent est inconnu)
//! - `φ(a, a) = (1 + F(a)) / 2`
//! - `φ(a, b) = (φ(p1(a), b) + φ(p2(a), b)) / 2` lorsque `a` n'est pas un
//!   ancêtre de `b` ; un parent inconnu contribue 0.
//!
//! Pour garantir que `a` n'est pas un ancêtre de `b`, on développe toujours
//! l'individu de rang le plus élevé, le rang étant `1 + max(rang des parents)`
//! (0 pour un individu sans parent connu).

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::Hash;

/// Erreurs de cohérence du graphe de parenté.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PedigreeError<Id> {
    /// Un individu est son propre ancêtre.
    Cycle(Id),
    /// Plus de deux parents déclarés pour un même individu.
    TooManyParents(Id),
}

impl<Id: fmt::Debug> fmt::Display for PedigreeError<Id> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PedigreeError::Cycle(id) => {
                write!(f, "cycle de parenté détecté autour de {id:?}")
            }
            PedigreeError::TooManyParents(id) => {
                write!(f, "plus de deux parents déclarés pour {id:?}")
            }
        }
    }
}

impl<Id: fmt::Debug> std::error::Error for PedigreeError<Id> {}

/// Graphe d'ascendance : pour chaque individu, ses parents connus (0 à 2).
#[derive(Debug, Clone)]
pub struct Pedigree<Id> {
    parents: HashMap<Id, Vec<Id>>,
}

impl<Id: Copy + Eq + Hash> Default for Pedigree<Id> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Id: Copy + Eq + Hash> Pedigree<Id> {
    pub fn new() -> Self {
        Self {
            parents: HashMap::new(),
        }
    }

    /// Déclare un lien enfant → parent. Les doublons sont ignorés.
    pub fn add_parent(&mut self, child: Id, parent: Id) {
        let list = self.parents.entry(child).or_default();
        if !list.contains(&parent) {
            list.push(parent);
        }
    }

    /// Déclare les deux parents d'un individu.
    pub fn with_parents(mut self, child: Id, father: Id, mother: Id) -> Self {
        self.add_parent(child, father);
        self.add_parent(child, mother);
        self
    }

    fn parents_of(&self, id: Id) -> &[Id] {
        self.parents.get(&id).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Coefficient de consanguinité de `person` (entre 0 et 1).
    pub fn inbreeding(&self, person: Id) -> Result<f64, PedigreeError<Id>> {
        Kinship::new(self).inbreeding(person)
    }

    /// Coefficient de parenté entre deux individus (probabilité qu'un allèle
    /// tiré au hasard chez chacun soit identique par descendance).
    pub fn kinship(&self, a: Id, b: Id) -> Result<f64, PedigreeError<Id>> {
        Kinship::new(self).kinship(a, b)
    }
}

struct Kinship<'a, Id> {
    pedigree: &'a Pedigree<Id>,
    rank: HashMap<Id, u32>,
    phi: HashMap<(Id, Id), f64>,
    inbreeding: HashMap<Id, f64>,
}

impl<'a, Id: Copy + Eq + Hash> Kinship<'a, Id> {
    fn new(pedigree: &'a Pedigree<Id>) -> Self {
        Self {
            pedigree,
            rank: HashMap::new(),
            phi: HashMap::new(),
            inbreeding: HashMap::new(),
        }
    }

    fn parents(&self, id: Id) -> Result<&'a [Id], PedigreeError<Id>> {
        let parents = self.pedigree.parents_of(id);
        if parents.len() > 2 {
            return Err(PedigreeError::TooManyParents(id));
        }
        Ok(parents)
    }

    /// Rang topologique : tout parent a un rang strictement inférieur à son
    /// enfant. Calcul itératif (pas de récursion profonde) avec détection de
    /// cycle.
    fn rank(&mut self, id: Id) -> Result<u32, PedigreeError<Id>> {
        if let Some(&r) = self.rank.get(&id) {
            return Ok(r);
        }
        let mut in_progress: HashSet<Id> = HashSet::new();
        let mut stack = vec![id];
        while let Some(&current) = stack.last() {
            if self.rank.contains_key(&current) {
                stack.pop();
                continue;
            }
            in_progress.insert(current);
            let parents = self.parents(current)?;
            let mut pending = false;
            for &p in parents {
                if !self.rank.contains_key(&p) {
                    if in_progress.contains(&p) {
                        return Err(PedigreeError::Cycle(p));
                    }
                    stack.push(p);
                    pending = true;
                }
            }
            if !pending {
                let r = parents
                    .iter()
                    .map(|p| self.rank[p] + 1)
                    .max()
                    .unwrap_or(0);
                self.rank.insert(current, r);
                in_progress.remove(&current);
                stack.pop();
            }
        }
        Ok(self.rank[&id])
    }

    fn inbreeding(&mut self, id: Id) -> Result<f64, PedigreeError<Id>> {
        if let Some(&f) = self.inbreeding.get(&id) {
            return Ok(f);
        }
        let parents = self.parents(id)?;
        let f = match parents {
            [p1, p2] => self.kinship(*p1, *p2)?,
            _ => 0.0,
        };
        self.inbreeding.insert(id, f);
        Ok(f)
    }

    fn kinship(&mut self, a: Id, b: Id) -> Result<f64, PedigreeError<Id>> {
        if a == b {
            return Ok((1.0 + self.inbreeding(a)?) / 2.0);
        }
        if let Some(&v) = self.phi.get(&(a, b)) {
            return Ok(v);
        }
        // On développe l'individu de rang le plus élevé : il ne peut pas être
        // un ancêtre de l'autre.
        let (younger, other) = if self.rank(a)? >= self.rank(b)? {
            (a, b)
        } else {
            (b, a)
        };
        let mut value = 0.0;
        for &p in self.parents(younger)? {
            value += self.kinship(p, other)? / 2.0;
        }
        self.phi.insert((a, b), value);
        self.phi.insert((b, a), value);
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-12;

    fn assert_close(actual: f64, expected: f64) {
        assert!(
            (actual - expected).abs() < EPS,
            "attendu {expected}, obtenu {actual}"
        );
    }

    #[test]
    fn sans_parents_connus() {
        let p: Pedigree<u32> = Pedigree::new();
        assert_close(p.inbreeding(1).unwrap(), 0.0);
    }

    #[test]
    fn un_seul_parent_connu() {
        let mut p = Pedigree::new();
        p.add_parent(3, 1);
        assert_close(p.inbreeding(3).unwrap(), 0.0);
    }

    #[test]
    fn parents_non_apparentes() {
        let p = Pedigree::new().with_parents(3, 1, 2);
        assert_close(p.inbreeding(3).unwrap(), 0.0);
    }

    /// Enfant d'un frère et d'une sœur : F = 1/4.
    #[test]
    fn enfant_de_frere_et_soeur() {
        let p = Pedigree::new()
            .with_parents(3, 1, 2) // frère
            .with_parents(4, 1, 2) // sœur
            .with_parents(5, 3, 4);
        assert_close(p.inbreeding(5).unwrap(), 0.25);
    }

    /// Enfant de demi-frère et demi-sœur (un parent commun) : F = 1/8.
    #[test]
    fn enfant_de_demi_frere_et_demi_soeur() {
        let p = Pedigree::new()
            .with_parents(4, 1, 2)
            .with_parents(5, 1, 3)
            .with_parents(6, 4, 5);
        assert_close(p.inbreeding(6).unwrap(), 0.125);
    }

    /// Enfant de cousins germains : F = 1/16.
    #[test]
    fn enfant_de_cousins_germains() {
        let p = Pedigree::new()
            .with_parents(3, 1, 2) // frère
            .with_parents(4, 1, 2) // sœur
            .with_parents(7, 3, 5) // cousin, fils de 3
            .with_parents(8, 4, 6) // cousine, fille de 4
            .with_parents(9, 7, 8);
        assert_close(p.inbreeding(9).unwrap(), 0.0625);
    }

    /// Enfant de doubles cousins germains (deux frères épousent deux sœurs) :
    /// F = 1/8.
    #[test]
    fn enfant_de_doubles_cousins_germains() {
        let p = Pedigree::new()
            .with_parents(5, 1, 2) // frère A
            .with_parents(6, 1, 2) // frère B
            .with_parents(7, 3, 4) // sœur C
            .with_parents(8, 3, 4) // sœur D
            .with_parents(9, 5, 7)
            .with_parents(10, 6, 8)
            .with_parents(11, 9, 10);
        assert_close(p.inbreeding(11).unwrap(), 0.125);
    }

    /// Deux générations d'unions frère/sœur : l'ancêtre commun est lui-même
    /// consanguin. Récurrence F_t = (1 + 2 F_{t-1} + F_{t-2}) / 4 → 3/8.
    #[test]
    fn deux_generations_frere_soeur() {
        let p = Pedigree::new()
            .with_parents(3, 1, 2)
            .with_parents(4, 1, 2)
            .with_parents(5, 3, 4) // F = 1/4
            .with_parents(6, 3, 4) // F = 1/4
            .with_parents(7, 5, 6);
        assert_close(p.inbreeding(5).unwrap(), 0.25);
        assert_close(p.inbreeding(7).unwrap(), 0.375);
    }

    /// Enfant d'un parent et de son propre enfant : F = 1/4.
    #[test]
    fn enfant_parent_enfant() {
        let p = Pedigree::new()
            .with_parents(3, 1, 2)
            .with_parents(4, 1, 3);
        assert_close(p.inbreeding(4).unwrap(), 0.25);
    }

    #[test]
    fn coefficients_de_parente() {
        let p = Pedigree::new()
            .with_parents(3, 1, 2)
            .with_parents(4, 1, 2);
        assert_close(p.kinship(3, 3).unwrap(), 0.5);
        assert_close(p.kinship(3, 4).unwrap(), 0.25); // frère et sœur
        assert_close(p.kinship(1, 3).unwrap(), 0.25); // parent / enfant
        assert_close(p.kinship(1, 2).unwrap(), 0.0);
    }

    #[test]
    fn cycle_detecte() {
        let mut p = Pedigree::new();
        p.add_parent(1, 2);
        p.add_parent(2, 3);
        p.add_parent(3, 1);
        p.add_parent(4, 1);
        p.add_parent(4, 5);
        assert!(matches!(p.inbreeding(4), Err(PedigreeError::Cycle(_))));
    }

    #[test]
    fn trop_de_parents() {
        let mut p = Pedigree::new();
        p.add_parent(4, 1);
        p.add_parent(4, 2);
        p.add_parent(4, 3);
        assert_eq!(p.inbreeding(4), Err(PedigreeError::TooManyParents(4)));
    }
}
