-- Migration 002 : naissances, mariages et décès datés, avec lieux et sources.

-- Précision des dates (jour, mois ou année) : « mars 1850 » est stocké au
-- 1er mars 1850 avec la précision « month ».
ALTER TABLE events ADD COLUMN IF NOT EXISTS date_granularity VARCHAR(5);
ALTER TABLE events ADD COLUMN IF NOT EXISTS date_end_granularity VARCHAR(5);
UPDATE events SET date_granularity = 'day'
    WHERE date_value IS NOT NULL AND date_granularity IS NULL;

-- Traçabilité : dernier wizard ayant modifié l'événement.
ALTER TABLE events ADD COLUMN IF NOT EXISTS updated_at TIMESTAMP NOT NULL DEFAULT NOW();
ALTER TABLE events ADD COLUMN IF NOT EXISTS updated_by UUID REFERENCES wizards(id);

-- Cohérence : un événement appartient soit à une personne soit à une
-- famille ; qualificatifs et précisions connus.
ALTER TABLE events ADD CONSTRAINT events_single_owner
    CHECK ((person_id IS NULL) <> (family_id IS NULL));
ALTER TABLE events ADD CONSTRAINT events_date_type_known
    CHECK (date_type IN ('exact', 'about', 'before', 'after', 'between', 'unknown'));
ALTER TABLE events ADD CONSTRAINT events_granularity_known
    CHECK (date_granularity IS NULL OR date_granularity IN ('day', 'month', 'year'));
ALTER TABLE events ADD CONSTRAINT events_end_granularity_known
    CHECK (date_end_granularity IS NULL OR date_end_granularity IN ('day', 'month', 'year'));

-- Une seule naissance et un seul décès par personne, un seul mariage par
-- famille (les autres événements restent multiples).
CREATE UNIQUE INDEX IF NOT EXISTS events_one_birth_or_death
    ON events (person_id, event_type)
    WHERE person_id IS NOT NULL AND event_type IN ('Birth', 'Death');
CREATE UNIQUE INDEX IF NOT EXISTS events_one_marriage
    ON events (family_id, event_type)
    WHERE family_id IS NOT NULL AND event_type = 'Marriage';

-- Lieux partagés : « Lyon » et « lyon » désignent le même lieu.
CREATE UNIQUE INDEX IF NOT EXISTS places_name_unique ON places (lower(name));

-- Ordre d'affichage des sources d'un événement.
ALTER TABLE event_sources ADD COLUMN IF NOT EXISTS position INTEGER NOT NULL DEFAULT 0;
CREATE INDEX IF NOT EXISTS idx_event_sources_source ON event_sources (source_id);
