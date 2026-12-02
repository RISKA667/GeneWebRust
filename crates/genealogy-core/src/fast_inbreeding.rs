//! Consanguinité par l'algorithme de Meuwissen et Luo (1992), « Computing
//! inbreeding coefficients in large populations », Genetics Selection
//! Evolution 24:305-313.
//!
//! Les ancêtres sont numérotés de sorte que les parents précèdent leurs
//! enfants. Pour chaque individu `i`, dans cet ordre, on parcourt ses
//! ascendants du plus récent au plus ancien en propageant les coefficients
//! de la ligne `i` du facteur de Cholesky de la matrice de parenté :
//! `F_i = Σ_j L_ij² D_j − 1`, avec `D_j` la variance d'échantillonnage
//! mendélien de `j` (1 sans parent connu, ¾ − ¼F_p avec un parent,
//! ½ − ¼(F_père + F_mère) avec deux).
//!
//! Mémoire linéaire en la taille de l'ascendance (le calcul de Malécot
//! mémorise des paires, en nombre quadratique) ; temps borné par un budget
//! d'opérations.

use std::collections::{BinaryHeap, HashMap, HashSet};
use std::hash::Hash;

use crate::kinship::{Pedigree, PedigreeError};

/// Ordre topologique (parents avant enfants) de l'ascendance de `roots`.
fn topological<Id: Copy + Eq + Hash>(
    roots: &[Id],
    parents: &dyn Fn(Id) -> Vec<Id>,
) -> Result<Vec<Id>, PedigreeError<Id>> {
    let mut order = Vec::new();
    let mut done: HashSet<Id> = HashSet::new();
    let mut in_progress: HashSet<Id> = HashSet::new();
    for &root in roots {
        if done.contains(&root) {
            continue;
        }
        // Parcours en profondeur itératif : (individu, parents déjà empilés).
        let mut stack = vec![(root, false)];
        while let Some((id, expanded)) = stack.pop() {
            if done.contains(&id) {
                continue;
            }
            if expanded {
                in_progress.remove(&id);
                done.insert(id);
                order.push(id);
                continue;
            }
            if !in_progress.insert(id) {
                return Err(PedigreeError::Cycle(id));
            }
            stack.push((id, true));
            for p in parents(id) {
                if in_progress.contains(&p) {
                    return Err(PedigreeError::Cycle(p));
                }
                if !done.contains(&p) {
                    stack.push((p, false));
                }
            }
        }
    }
    Ok(order)
}

/// Coefficients de consanguinité de `targets` (dans le même ordre), en au
/// plus `max_ops` opérations élémentaires.
pub fn inbreeding_many<Id: Copy + Eq + Hash>(
    pedigree: &Pedigree<Id>,
    targets: &[Id],
    max_ops: u64,
) -> Result<Vec<f64>, PedigreeError<Id>> {
    let parents_of = |id: Id| pedigree.parents_list(id);
    for &t in targets {
        if parents_of(t).len() > 2 {
            return Err(PedigreeError::TooManyParents(t));
        }
    }
    let order = topological(targets, &|id| parents_of(id))?;
    let index: HashMap<Id, usize> = order.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let n = order.len();
    let mut parents: Vec<(Option<usize>, Option<usize>)> = Vec::with_capacity(n);
    for &id in &order {
        let p = parents_of(id);
        if p.len() > 2 {
            return Err(PedigreeError::TooManyParents(id));
        }
        parents.push((p.first().map(|x| index[x]), p.get(1).map(|x| index[x])));
    }

    let mut f = vec![0.0f64; n];
    let mut d = vec![0.0f64; n];
    let mut l = vec![0.0f64; n];
    let mut queued = vec![false; n];
    let mut ops: u64 = 0;
    for i in 0..n {
        let (s, m) = parents[i];
        d[i] = match (s, m) {
            (Some(s), Some(m)) => 0.5 - 0.25 * (f[s] + f[m]),
            (Some(p), None) | (None, Some(p)) => 0.75 - 0.25 * f[p],
            (None, None) => 1.0,
        };
        if s.is_none() || m.is_none() {
            f[i] = 0.0;
            continue;
        }
        // Frère ou sœur du précédent (mêmes parents) : même coefficient.
        if i > 0 && parents[i - 1] == (s, m) {
            f[i] = f[i - 1];
            continue;
        }
        let mut heap = BinaryHeap::new();
        let mut sum = 0.0;
        l[i] = 1.0;
        heap.push(i);
        queued[i] = true;
        while let Some(j) = heap.pop() {
            ops += 1;
            if ops > max_ops {
                return Err(PedigreeError::TooComplex);
            }
            queued[j] = false;
            let lj = l[j];
            sum += lj * lj * d[j];
            let (ps, pm) = parents[j];
            for p in [ps, pm].into_iter().flatten() {
                l[p] += 0.5 * lj;
                if !queued[p] {
                    queued[p] = true;
                    heap.push(p);
                }
            }
            l[j] = 0.0;
        }
        f[i] = sum - 1.0;
    }
    Ok(targets.iter().map(|t| f[index[t]].max(0.0)).collect())
}

/// Coefficient de consanguinité d'un individu.
pub fn inbreeding<Id: Copy + Eq + Hash>(
    pedigree: &Pedigree<Id>,
    person: Id,
    max_ops: u64,
) -> Result<f64, PedigreeError<Id>> {
    Ok(inbreeding_many(pedigree, &[person], max_ops)?[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f64 = 1e-12;
    const UNLIMITED: u64 = u64::MAX;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < EPS
    }

    #[test]
    fn cas_de_reference() {
        let sibs = Pedigree::new().with_parents(3, 1, 2).with_parents(4, 1, 2).with_parents(5, 3, 4);
        assert!(close(inbreeding(&sibs, 5, UNLIMITED).unwrap(), 0.25));
        let half = Pedigree::new().with_parents(4, 1, 2).with_parents(5, 1, 3).with_parents(6, 4, 5);
        assert!(close(inbreeding(&half, 6, UNLIMITED).unwrap(), 0.125));
        let cousins = Pedigree::new()
            .with_parents(3, 1, 2)
            .with_parents(4, 1, 2)
            .with_parents(7, 3, 5)
            .with_parents(8, 4, 6)
            .with_parents(9, 7, 8);
        assert!(close(inbreeding(&cousins, 9, UNLIMITED).unwrap(), 0.0625));
        let two_gen = Pedigree::new()
            .with_parents(3, 1, 2)
            .with_parents(4, 1, 2)
            .with_parents(5, 3, 4)
            .with_parents(6, 3, 4)
            .with_parents(7, 5, 6);
        assert!(close(inbreeding(&two_gen, 7, UNLIMITED).unwrap(), 0.375));
        let parent_child = Pedigree::new().with_parents(3, 1, 2).with_parents(4, 1, 3);
        assert!(close(inbreeding(&parent_child, 4, UNLIMITED).unwrap(), 0.25));
    }

    #[test]
    fn identique_a_malecot_sur_des_arbres_aleatoires() {
        // Populations aléatoires très consanguines : 12 générations de 12
        // individus, couples tirés au hasard (générateur déterministe).
        let mut seed: u64 = 2024;
        let mut rnd = |n: u32| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as u32) % n
        };
        for trial in 0..20 {
            let width = 6 + trial % 7;
            let mut p = Pedigree::new();
            for g in 1..12u32 {
                for i in 0..width {
                    let (a, b) = (rnd(width), rnd(width));
                    if a != b {
                        p.add_parent(g * 100 + i, (g - 1) * 100 + a);
                        p.add_parent(g * 100 + i, (g - 1) * 100 + b);
                    }
                }
            }
            let targets: Vec<u32> = (0..width).map(|i| 1100 + i).collect();
            let fast = inbreeding_many(&p, &targets, UNLIMITED).unwrap();
            for (t, f) in targets.iter().zip(fast) {
                let reference = p.inbreeding(*t).unwrap();
                assert!(close(f, reference), "essai {trial}, individu {t} : {f} ≠ {reference}");
            }
        }
    }

    #[test]
    fn budget_et_erreurs() {
        let p = Pedigree::new().with_parents(3, 1, 2).with_parents(4, 1, 2).with_parents(5, 3, 4);
        assert_eq!(inbreeding(&p, 5, 2), Err(PedigreeError::TooComplex));
        let mut cycle = Pedigree::new();
        cycle.add_parent(1, 2);
        cycle.add_parent(2, 1);
        assert!(matches!(inbreeding(&cycle, 1, UNLIMITED), Err(PedigreeError::Cycle(_))));
        assert!(close(inbreeding(&Pedigree::<u32>::new(), 1, UNLIMITED).unwrap(), 0.0));
    }

    #[test]
    fn grande_population_memoire_lineaire() {
        // 60 générations × 80 individus (≈ 4 800 ancêtres, implexe massif) :
        // la mémoire reste proportionnelle à l'ascendance ; le temps dépend
        // de la somme des tailles d'ascendance, d'où le budget d'opérations.
        let mut seed: u64 = 7;
        let mut rnd = |n: u32| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as u32) % n
        };
        // Hommes 0..40, femmes 40..80 à chaque génération.
        let mut p = Pedigree::new();
        for g in 1..60u32 {
            for i in 0..80 {
                p.add_parent(g * 1000 + i, (g - 1) * 1000 + rnd(40));
                p.add_parent(g * 1000 + i, (g - 1) * 1000 + 40 + rnd(40));
            }
        }
        let f = inbreeding(&p, 59_000, 100_000_000).unwrap();
        assert!((0.0..1.0).contains(&f), "{f}");
        assert_eq!(inbreeding(&p, 59_000, 1_000), Err(PedigreeError::TooComplex));
    }
}
