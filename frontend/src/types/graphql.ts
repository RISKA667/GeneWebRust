// Valeurs de l'énumération GraphQL `SexGql` (async-graphql les expose en MAJUSCULES).
export type Sex = "MALE" | "FEMALE" | "UNKNOWN";

export interface DateSummary {
  /** « 12 mars 1850 », « vers 1850 »… */
  display: string;
  /** « le 12 mars 1850 », « en 1850 »… (à insérer dans une phrase) */
  phrase: string;
  year: number;
}

export interface PlaceSummary {
  id: string;
  name: string;
}

export type CoordinatesSource = "MANUAL" | "NOMINATIM";

export interface Place extends PlaceSummary {
  locality: string | null;
  city: string | null;
  county: string | null;
  state: string | null;
  country: string | null;
  latitude: number | null;
  longitude: number | null;
  coordinatesSource: CoordinatesSource | null;
  externalRef: string | null;
  mapUrl: string | null;
  notes: string | null;
}

export interface PlaceCounts {
  births: number;
  marriages: number;
  deaths: number;
  total: number;
}

export interface PlaceIndexEntry extends PlaceCounts {
  place: Place;
}

export interface PlaceEvent {
  kind: "BIRTH" | "MARRIAGE" | "DEATH";
  date: DateSummary | null;
  persons: PersonSummary[];
}

export interface PlaceDetails extends PlaceCounts {
  place: Place;
  events: PlaceEvent[];
}

export interface GeocodeCandidate {
  label: string;
  latitude: number;
  longitude: number;
  locality: string | null;
  city: string | null;
  county: string | null;
  state: string | null;
  country: string | null;
  externalRef: string | null;
}

export interface PlaceInput {
  name: string;
  locality?: string | null;
  city?: string | null;
  county?: string | null;
  state?: string | null;
  country?: string | null;
  latitude?: number | null;
  longitude?: number | null;
  coordinatesSource?: CoordinatesSource | null;
  externalRef?: string | null;
  notes?: string | null;
}

export interface EventSummary {
  date: DateSummary | null;
  place: PlaceSummary | null;
}

export interface Source {
  id: string;
  title: string;
  author: string | null;
  publicationInfo: string | null;
  repository: string | null;
  notes: string | null;
}

export interface EventDetails extends EventSummary {
  id: string;
  notes: string | null;
  sources: Source[];
}

export interface PersonSummary {
  id: string;
  firstName: string;
  surname: string;
  surnamePrefix?: string | null;
  sex: Sex;
  public: boolean;
  birth?: EventSummary | null;
  death?: EventSummary | null;
}

export interface PersonDetails extends PersonSummary {
  nicknames: string[];
  notes?: string | null;
  birth: EventDetails | null;
  death: EventDetails | null;
}

export interface SourceInput {
  title: string;
  author?: string | null;
  publicationInfo?: string | null;
  repository?: string | null;
  notes?: string | null;
}

export interface EventInput {
  date: string;
  /** Lieu existant choisi dans la liste (prioritaire sur `place`). */
  placeId: string | null;
  /** Nom saisi : lieu existant s'il est unique, sinon nouveau lieu. */
  place: string;
  notes: string;
  sources: SourceInput[];
}

export interface PedigreeEntry {
  sosa: number;
  generation: number;
  person: PersonSummary;
}

export interface UnionSummary {
  familyId: string;
  marriage: EventDetails | null;
  spouse: PersonSummary | null;
  children: PersonSummary[];
}

export interface PersonFamily {
  parents: PersonSummary[];
  unions: UnionSummary[];
  siblings: PersonSummary[];
}

export interface RelationshipLink {
  label: string;
  sentence: string;
  generationsFromPerson1: number;
  generationsFromPerson2: number;
  civilDegree: number;
  canonicalDegree: number;
  half: boolean;
  commonAncestors: PersonSummary[];
}

export interface RelationshipPayload {
  degree: number;
  description: string;
  label: string;
  kinship: number | null;
  person1: string;
  person2: string;
  links: RelationshipLink[];
}
