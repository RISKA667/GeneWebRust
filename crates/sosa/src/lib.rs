//! Numérotation de Sosa-Stradonitz : la personne de départ porte le numéro
//! 1, le père de la case `n` porte `2n`, la mère `2n + 1`.
//!
//! Un ancêtre présent plusieurs fois dans l'arbre (implexe) reçoit tous ses
//! numéros. Les numéros tiennent sur 64 bits jusqu'à la 64e génération ; au
//! delà, la numérotation s'arrête.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;

/// Génération la plus profonde numérotable sur 64 bits (le numéro 2^63
/// ouvre la 64e génération).
pub const MAX_GENERATION: u32 = 64;

/// Numéro du père de la case `n` (`None` en cas de débordement).
pub fn father(n: u64) -> Option<u64> {
    n.checked_mul(2)
}

/// Numéro de la mère de la case `n`.
pub fn mother(n: u64) -> Option<u64> {
    n.checked_mul(2).and_then(|x| x.checked_add(1))
}

/// Numéro de l'enfant de la case `n` (1 n'a pas d'enfant dans l'arbre).
pub fn child(n: u64) -> Option<u64> {
    (n > 1).then_some(n / 2)
}

/// Génération d'un numéro : 1 pour la personne, 2 pour ses parents…
pub fn generation(n: u64) -> u32 {
    assert!(n > 0, "les numéros de Sosa commencent à 1");
    u64::BITS - n.leading_zeros()
}

/// La case `n` est-elle celle d'un homme (numéro pair, hors 1) ?
pub fn is_paternal(n: u64) -> bool {
    n > 1 && n.is_multiple_of(2)
}

/// Numérote l'ascendance de `root` sur `generations` générations au plus
/// (1 : la personne seule). `parents` renvoie (père, mère) d'un individu.
///
/// Chaque ancêtre reçoit la liste croissante de ses numéros. Un cycle dans
/// les données ne fait pas boucler le calcul : la profondeur est bornée.
pub fn compute_sosa<Id, F>(root: Id, generations: u32, mut parents: F) -> HashMap<Id, Vec<u64>>
where
    Id: Copy + Eq + Hash,
    F: FnMut(Id) -> (Option<Id>, Option<Id>),
{
    let generations = generations.clamp(1, MAX_GENERATION);
    let mut numbering: HashMap<Id, Vec<u64>> = HashMap::new();
    let mut queue = VecDeque::from([(root, 1u64)]);
    while let Some((id, n)) = queue.pop_front() {
        numbering.entry(id).or_default().push(n);
        if generation(n) >= generations {
            continue;
        }
        let (f, m) = parents(id);
        if let (Some(f), Some(nf)) = (f, father(n)) {
            queue.push_back((f, nf));
        }
        if let (Some(m), Some(nm)) = (m, mother(n)) {
            queue.push_back((m, nm));
        }
    }
    for numbers in numbering.values_mut() {
        numbers.sort_unstable();
    }
    numbering
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(links: &[(u32, u32, u32)]) -> impl FnMut(u32) -> (Option<u32>, Option<u32>) + '_ {
        move |id| {
            links
                .iter()
                .find(|(c, _, _)| *c == id)
                .map(|(_, f, m)| (Some(*f), Some(*m)))
                .unwrap_or((None, None))
        }
    }

    #[test]
    fn relations_entre_numeros() {
        assert_eq!(father(1), Some(2));
        assert_eq!(mother(1), Some(3));
        assert_eq!(father(6), Some(12));
        assert_eq!(mother(6), Some(13));
        assert_eq!(child(13), Some(6));
        assert_eq!(child(1), None);
        assert!(is_paternal(12) && !is_paternal(13) && !is_paternal(1));
    }

    #[test]
    fn generations() {
        assert_eq!(generation(1), 1);
        assert_eq!(generation(3), 2);
        assert_eq!(generation(4), 3);
        assert_eq!(generation(15), 4);
        assert_eq!(generation(u64::MAX), 64);
    }

    #[test]
    fn debordement_detecte() {
        assert_eq!(father(u64::MAX / 2 + 1), None);
        // 2^63 − 1 → mère 2^64 − 1 : dernier numéro représentable.
        assert_eq!(mother(u64::MAX / 2), Some(u64::MAX));
        assert_eq!(mother(u64::MAX / 2 + 1), None);
    }

    #[test]
    fn numerotation_simple() {
        // 1 a pour parents 2 × 3 ; 3 a pour parents 6 × 7.
        let links = [(1, 20, 30), (30, 60, 70)];
        let n = compute_sosa(1, 10, tree(&links));
        assert_eq!(n[&1], vec![1]);
        assert_eq!(n[&20], vec![2]);
        assert_eq!(n[&30], vec![3]);
        assert_eq!(n[&60], vec![6]);
        assert_eq!(n[&70], vec![7]);
        assert_eq!(n.len(), 5);
    }

    #[test]
    fn implexe_tous_les_numeros() {
        // Parents cousins germains : 90 × 91 sont les grands-parents
        // paternels du père ET maternels de la mère.
        let links = [(1, 2, 3), (2, 4, 5), (3, 6, 7), (4, 90, 91), (7, 90, 91)];
        let n = compute_sosa(1, 10, tree(&links));
        assert_eq!(n[&90], vec![8, 14]);
        assert_eq!(n[&91], vec![9, 15]);
    }

    #[test]
    fn profondeur_bornee() {
        let links = [(1, 2, 3), (2, 4, 5)];
        let n = compute_sosa(1, 2, tree(&links));
        assert!(n.contains_key(&2) && !n.contains_key(&4));
        assert_eq!(compute_sosa(1, 1, tree(&links)).len(), 1);
    }

    #[test]
    fn cycle_ne_boucle_pas() {
        // 1 est son propre grand-père (données erronées).
        let links = [(1, 2, 3), (2, 1, 5)];
        let n = compute_sosa(1, 6, tree(&links));
        assert_eq!(n[&1], vec![1, 4, 16]);
    }

    #[test]
    fn soixante_quatre_generations_sans_debordement() {
        // Lignée paternelle de 100 générations : numéros 2^k.
        let mut chain = |id: u32| (if id < 100 { Some(id + 1) } else { None }, None);
        let n = compute_sosa(0u32, 200, &mut chain);
        assert_eq!(n[&63], vec![1u64 << 63]);
        assert!(!n.contains_key(&64), "au-delà de 64 générations : arrêt");
    }
}
