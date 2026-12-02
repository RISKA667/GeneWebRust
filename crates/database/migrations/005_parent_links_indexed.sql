-- Migration 005 : vue parent_links réécrite sans UNION ALL.
--
-- Avec l'union, PostgreSQL relisait toute la table family_children à chaque
-- itération des requêtes récursives (970 ms pour 30 000 ancêtres sur une
-- base de 100 000 personnes). En dépliant père et mère par LATERAL, chaque
-- pas suit les index (family_children_one_family, families_pkey) : 130 ms,
-- et le coût dépend de la taille de l'ascendance, plus de celle de la base.
CREATE OR REPLACE VIEW parent_links AS
    SELECT fc.child_id AS child, p.parent, p.role
    FROM family_children fc
    JOIN families f ON f.id = fc.family_id
    CROSS JOIN LATERAL (VALUES (f.father_id, 'father'), (f.mother_id, 'mother')) AS p(parent, role)
    WHERE p.parent IS NOT NULL;
