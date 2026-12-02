-- Migration 003 : lieux identifiés et géolocalisés.

-- Chaque lieu est une entité à part entière, désignée par son identifiant :
-- deux communes homonymes (« Saint-Martin ») peuvent coexister. Le nom reste
-- indexé (sans tenir compte de la casse) pour la recherche.
DROP INDEX IF EXISTS places_name_unique;
CREATE INDEX IF NOT EXISTS idx_places_name_lower ON places (lower(name));

-- Origine des coordonnées (saisie manuelle ou géocodage OpenStreetMap),
-- référence externe (« osm:relation/120965 »), notes et traçabilité.
ALTER TABLE places ADD COLUMN IF NOT EXISTS coordinates_source VARCHAR(20);
ALTER TABLE places ADD COLUMN IF NOT EXISTS external_ref VARCHAR(100);
ALTER TABLE places ADD COLUMN IF NOT EXISTS notes TEXT;
ALTER TABLE places ADD COLUMN IF NOT EXISTS created_at TIMESTAMP NOT NULL DEFAULT NOW();
ALTER TABLE places ADD COLUMN IF NOT EXISTS updated_at TIMESTAMP NOT NULL DEFAULT NOW();
ALTER TABLE places ADD COLUMN IF NOT EXISTS updated_by UUID REFERENCES wizards(id);

-- Coordonnées en degrés décimaux (WGS 84), toujours par paire et dans les
-- bornes terrestres.
ALTER TABLE places ADD CONSTRAINT places_latitude_range
    CHECK (latitude IS NULL OR latitude BETWEEN -90 AND 90);
ALTER TABLE places ADD CONSTRAINT places_longitude_range
    CHECK (longitude IS NULL OR longitude BETWEEN -180 AND 180);
ALTER TABLE places ADD CONSTRAINT places_coordinates_pair
    CHECK ((latitude IS NULL) = (longitude IS NULL));
ALTER TABLE places ADD CONSTRAINT places_coordinates_source_known
    CHECK (coordinates_source IS NULL OR coordinates_source IN ('manual', 'nominatim'));

-- Index des lieux : retrouver vite les événements d'un lieu.
CREATE INDEX IF NOT EXISTS idx_events_place ON events (place_id);
