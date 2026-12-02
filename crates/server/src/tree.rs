//! Construction de l'arbre d'ascendance (numérotation de Sosa-Stradonitz)
//! et de la famille proche, indépendamment du stockage.

use std::collections::HashMap;

use genealogy_types::PersonId;

/// Générations d'ascendants au plus dans un arbre (8 → 511 cases).
pub const MAX_PEDIGREE_GENERATIONS: u32 = 8;

/// Père et mère connus d'un individu.
pub type Parents = (Option<PersonId>, Option<PersonId>);

/// Génération suivante d'un arbre : le père de la case `n` occupe `2n`, la
/// mère `2n + 1`. Une même personne peut apparaître à plusieurs numéros
/// (implexe), comme dans un arbre papier.
pub fn next_generation(
    frontier: &[(u32, PersonId)],
    parents: &HashMap<PersonId, Parents>,
) -> Vec<(u32, PersonId)> {
    let mut next = Vec::new();
    for (sosa, id) in frontier {
        if let Some((father, mother)) = parents.get(id) {
            if let Some(father) = father {
                next.push((sosa * 2, *father));
            }
            if let Some(mother) = mother {
                next.push((sosa * 2 + 1, *mother));
            }
        }
    }
    next
}

/// Génération d'un numéro de Sosa (1 pour la racine, 2 pour les parents…).
pub fn generation_of(sosa: u32) -> u32 {
    u32::BITS - sosa.leading_zeros()
}

/// Ajoute des identifiants à une liste en évitant les doublons et en
/// conservant l'ordre.
pub fn push_unique(list: &mut Vec<PersonId>, ids: impl IntoIterator<Item = PersonId>) {
    for id in ids {
        if !list.contains(&id) {
            list.push(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn pid() -> PersonId {
        PersonId(Uuid::new_v4())
    }

    #[test]
    fn numerotation_de_sosa() {
        let (moi, pere, mere, gp, gm) = (pid(), pid(), pid(), pid(), pid());
        let parents = HashMap::from([(moi, (Some(pere), Some(mere))), (mere, (Some(gp), Some(gm)))]);
        let g2 = next_generation(&[(1, moi)], &parents);
        assert_eq!(g2, vec![(2, pere), (3, mere)]);
        let g3 = next_generation(&g2, &parents);
        // Père sans parents connus : seules les cases 6 et 7 sont remplies.
        assert_eq!(g3, vec![(6, gp), (7, gm)]);
    }

    #[test]
    fn parent_inconnu_laisse_la_case_vide() {
        let (moi, mere) = (pid(), pid());
        let parents = HashMap::from([(moi, (None, Some(mere)))]);
        assert_eq!(next_generation(&[(1, moi)], &parents), vec![(3, mere)]);
    }

    #[test]
    fn implexe_meme_personne_a_deux_numeros() {
        // Enfant de cousins germains : l'arrière-grand-père commun apparaît
        // deux fois à la génération 4.
        let (moi, p, m, gp1, gm1, gp2, gm2, aieul) =
            (pid(), pid(), pid(), pid(), pid(), pid(), pid(), pid());
        let parents = HashMap::from([
            (moi, (Some(p), Some(m))),
            (p, (Some(gp1), Some(gm1))),
            (m, (Some(gp2), Some(gm2))),
            (gp1, (Some(aieul), None)),
            (gm2, (Some(aieul), None)),
        ]);
        let g2 = next_generation(&[(1, moi)], &parents);
        let g3 = next_generation(&g2, &parents);
        let g4 = next_generation(&g3, &parents);
        assert_eq!(g4, vec![(8, aieul), (14, aieul)]);
    }

    #[test]
    fn generations() {
        assert_eq!(generation_of(1), 1);
        assert_eq!(generation_of(2), 2);
        assert_eq!(generation_of(3), 2);
        assert_eq!(generation_of(7), 3);
        assert_eq!(generation_of(8), 4);
        assert_eq!(generation_of(511), 9);
    }

    #[test]
    fn ajout_sans_doublon() {
        let (a, b) = (pid(), pid());
        let mut list = vec![a];
        push_unique(&mut list, [b, a, b]);
        assert_eq!(list, vec![a, b]);
    }
}
