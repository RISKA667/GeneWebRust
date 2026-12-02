-- Migration 004 : le graphe de parenté vit dans PostgreSQL (Neo4j retiré).
--
-- Comme dans GeneWeb, une personne a au plus une famille de parents. La
-- migration échoue si des données existantes contredisent cette règle :
-- les lister avec
--   SELECT child_id, count(*) FROM family_children GROUP BY child_id HAVING count(*) > 1;
CREATE UNIQUE INDEX IF NOT EXISTS family_children_one_family ON family_children (child_id);

CREATE INDEX IF NOT EXISTS idx_families_father ON families (father_id);
CREATE INDEX IF NOT EXISTS idx_families_mother ON families (mother_id);

-- Liens enfant → parent, parcourus par les requêtes récursives (ascendants,
-- consanguinité, parentés). Les filtres sur `child` utilisent l'index de
-- family_children ; ceux sur `parent`, les index ci-dessus.
CREATE OR REPLACE VIEW parent_links AS
    SELECT fc.child_id AS child, f.father_id AS parent, 'father' AS role
    FROM family_children fc JOIN families f ON f.id = fc.family_id
    WHERE f.father_id IS NOT NULL
    UNION ALL
    SELECT fc.child_id AS child, f.mother_id AS parent, 'mother' AS role
    FROM family_children fc JOIN families f ON f.id = fc.family_id
    WHERE f.mother_id IS NOT NULL;
