import { graphqlRequest } from "./graphqlClient";
import type {
  EventInput,
  GeocodeCandidate,
  Place,
  PlaceDetails,
  PlaceIndexEntry,
  PlaceInput,
  EventSummary,
  PedigreeEntry,
  PersonDetails,
  PersonFamily,
  PersonSummary,
  RelationshipPayload,
} from "../types/graphql";

/** Champs d'un lieu pour les listes (index, suggestions). */
const PLACE_BRIEF = "id name locality city county state country latitude longitude";
/** Tous les champs d'un lieu (fiche, édition). */
const PLACE = `${PLACE_BRIEF} coordinatesSource externalRef mapUrl notes`;
const BRIEF_EVENT = "date { display phrase year } place { id name }";
const SUMMARY = `id firstName surname surnamePrefix sex public birth { ${BRIEF_EVENT} } death { ${BRIEF_EVENT} }`;
const FULL_EVENT = `id date { display phrase year } place { ${PLACE} } notes sources { id title author publicationInfo repository notes }`;

export async function searchPersons(surname: string, firstName: string) {
  const data = await graphqlRequest<{ searchPersons: PersonSummary[] }>({
    query: `query Search($s: String!, $f: String!) {
      searchPersons(surname: $s, firstName: $f) { ${SUMMARY} }
    }`,
    variables: { s: surname, f: firstName },
  });
  return data.searchPersons;
}

export async function getPerson(id: string) {
  const data = await graphqlRequest<{ person: PersonDetails | null }>({
    query: `query Person($id: ID!) {
      person(id: $id) {
        id firstName surname surnamePrefix sex public nicknames notes
        birth { ${FULL_EVENT} }
        death { ${FULL_EVENT} }
      }
    }`,
    variables: { id },
  });
  return data.person;
}

export async function getPedigree(id: string, generations: number) {
  const data = await graphqlRequest<{ pedigree: PedigreeEntry[] }>({
    query: `query Pedigree($id: ID!, $g: Int!) {
      pedigree(personId: $id, generations: $g) { sosa generation person { ${SUMMARY} } }
    }`,
    variables: { id, g: generations },
  });
  return data.pedigree;
}

export async function getFamily(id: string) {
  const data = await graphqlRequest<{ family: PersonFamily }>({
    query: `query Family($id: ID!) {
      family(personId: $id) {
        parents { ${SUMMARY} }
        siblings { ${SUMMARY} }
        unions { familyId marriage { ${FULL_EVENT} } spouse { ${SUMMARY} } children { ${SUMMARY} } }
      }
    }`,
    variables: { id },
  });
  return data.family;
}

export async function getConsanguinity(id: string) {
  const data = await graphqlRequest<{ consanguinity: number }>({
    query: `query Consanguinity($id: ID!) { consanguinity(personId: $id) }`,
    variables: { id },
  });
  return data.consanguinity;
}

export async function getRelationship(a: string, b: string) {
  const data = await graphqlRequest<{ calculateRelationship: RelationshipPayload | null }>({
    query: `query Relationship($a: ID!, $b: ID!) {
      calculateRelationship(person1Id: $a, person2Id: $b) {
        person1 person2 degree description label kinship
        links {
          label sentence generationsFromPerson1 generationsFromPerson2 civilDegree canonicalDegree half
          commonAncestors { id firstName surname surnamePrefix sex public }
        }
      }
    }`,
    variables: { a, b },
  });
  return data.calculateRelationship;
}

export async function setPrivacy(id: string, isPublic: boolean) {
  const data = await graphqlRequest<{ setPersonPrivacy: { id: string; public: boolean } }>({
    query: `mutation Privacy($id: ID!, $p: Boolean!) {
      setPersonPrivacy(id: $id, public: $p) { id public }
    }`,
    variables: { id, p: isPublic },
  });
  return data.setPersonPrivacy.public;
}

function cleanInput(input: EventInput) {
  return {
    date: input.date.trim() || null,
    placeId: input.placeId,
    place: input.placeId ? null : input.place.trim() || null,
    notes: input.notes.trim() || null,
    sources: input.sources
      .filter((s) => s.title.trim())
      .map((s) => ({
        title: s.title.trim(),
        author: s.author?.trim() || null,
        publicationInfo: s.publicationInfo?.trim() || null,
        repository: s.repository?.trim() || null,
        notes: s.notes?.trim() || null,
      })),
  };
}

export async function setPersonEvent(personId: string, kind: "BIRTH" | "DEATH", input: EventInput) {
  await graphqlRequest({
    query: `mutation SetEvent($id: ID!, $k: PersonEventKind!, $i: EventInput!) {
      setPersonEvent(personId: $id, kind: $k, input: $i) { id }
    }`,
    variables: { id: personId, k: kind, i: cleanInput(input) },
  });
}

export async function clearPersonEvent(personId: string, kind: "BIRTH" | "DEATH") {
  await graphqlRequest({
    query: `mutation ClearEvent($id: ID!, $k: PersonEventKind!) { clearPersonEvent(personId: $id, kind: $k) }`,
    variables: { id: personId, k: kind },
  });
}

export async function setMarriage(familyId: string, input: EventInput) {
  await graphqlRequest({
    query: `mutation SetMarriage($f: ID!, $i: EventInput!) { setMarriage(familyId: $f, input: $i) { id } }`,
    variables: { f: familyId, i: cleanInput(input) },
  });
}

export async function clearMarriage(familyId: string) {
  await graphqlRequest({
    query: `mutation ClearMarriage($f: ID!) { clearMarriage(familyId: $f) }`,
    variables: { f: familyId },
  });
}

/** « 1850 – 1912 », « ° 1850 », « † 1912 » ou chaîne vide. */
export function lifespan(p: Pick<PersonSummary, "birth" | "death">) {
  const born = p.birth?.date?.year;
  const died = p.death?.date?.year;
  if (born && died) return `${born} – ${died}`;
  if (born) return `° ${born}`;
  if (died) return `† ${died}`;
  return "";
}

/** Accord selon le sexe : « Né » / « Née » / « Né(e) ». */
export function agree(sex: PersonSummary["sex"], masculine: string, feminine: string) {
  return sex === "MALE" ? masculine : sex === "FEMALE" ? feminine : `${masculine}(e)`;
}

/** « née le 12 mars 1850 à Lyon » (sans majuscule initiale). */
export function eventSentence(verb: string, event: EventSummary | null | undefined) {
  if (!event || (!event.date && !event.place)) return "";
  return [verb, event.date?.phrase, event.place ? `à ${event.place.name}` : ""].filter(Boolean).join(" ");
}

/** Nom affiché : « Prénom de NOM ». */
export function fullName(p: Pick<PersonSummary, "firstName" | "surname" | "surnamePrefix">) {
  return [p.firstName, p.surnamePrefix, p.surname].filter(Boolean).join(" ");
}

// ------------------------------------------------------------------ Lieux

export async function getPlaces(search: string, limit = 200, offset = 0) {
  const data = await graphqlRequest<{ places: { total: number; entries: PlaceIndexEntry[] } }>({
    query: `query Places($s: String!, $l: Int!, $o: Int!) {
      places(search: $s, limit: $l, offset: $o) {
        total entries { place { ${PLACE_BRIEF} } births marriages deaths total }
      }
    }`,
    variables: { s: search, l: limit, o: offset },
  });
  return data.places;
}

export async function getPlace(id: string) {
  const data = await graphqlRequest<{ place: PlaceDetails | null; geocoderEnabled: boolean }>({
    query: `query Place($id: ID!) {
      place(id: $id) {
        place { ${PLACE} } births marriages deaths total
        events { kind date { display phrase year } persons { ${SUMMARY} } }
      }
      geocoderEnabled
    }`,
    variables: { id },
  });
  return data;
}

function cleanPlace(input: PlaceInput) {
  const text = (v?: string | null) => v?.trim() || null;
  return {
    name: input.name.trim(),
    locality: text(input.locality),
    city: text(input.city),
    county: text(input.county),
    state: text(input.state),
    country: text(input.country),
    latitude: input.latitude ?? null,
    longitude: input.longitude ?? null,
    coordinatesSource: input.latitude == null ? null : input.coordinatesSource ?? "MANUAL",
    externalRef: text(input.externalRef),
    notes: text(input.notes),
  };
}

export async function updatePlace(id: string, input: PlaceInput) {
  const data = await graphqlRequest<{ updatePlace: Place }>({
    query: `mutation UpdatePlace($id: ID!, $i: PlaceInput!) { updatePlace(id: $id, input: $i) { ${PLACE} } }`,
    variables: { id, i: cleanPlace(input) },
  });
  return data.updatePlace;
}

export async function mergePlaces(sourceId: string, targetId: string) {
  const data = await graphqlRequest<{ mergePlaces: Place }>({
    query: `mutation Merge($s: ID!, $t: ID!) { mergePlaces(sourceId: $s, targetId: $t) { id } }`,
    variables: { s: sourceId, t: targetId },
  });
  return data.mergePlaces;
}

export async function geocodePlace(query: string) {
  const data = await graphqlRequest<{ geocodePlace: GeocodeCandidate[] }>({
    query: `mutation Geocode($q: String!) {
      geocodePlace(query: $q) { label latitude longitude locality city county state country externalRef }
    }`,
    variables: { q: query },
  });
  return data.geocodePlace;
}

/** Composantes d'un lieu absentes de son nom (« Isère · France »). */
export function placeDetails(place: Pick<Place, "name" | "locality" | "city" | "county" | "state" | "country">) {
  const name = place.name.toLowerCase();
  return [place.locality, place.city, place.county, place.state, place.country]
    .filter((part): part is string => !!part && !name.includes(part.toLowerCase()))
    .filter((part, i, all) => all.indexOf(part) === i)
    .join(" · ");
}

const coordinate = new Intl.NumberFormat("fr-FR", { minimumFractionDigits: 6, maximumFractionDigits: 6 });

/** « 45,757814° N · 4,832011° E » (6 décimales, ≈ 10 cm). */
export function formatCoordinates(latitude: number, longitude: number) {
  const lat = `${coordinate.format(Math.abs(latitude))}° ${latitude >= 0 ? "N" : "S"}`;
  const lon = `${coordinate.format(Math.abs(longitude))}° ${longitude >= 0 ? "E" : "O"}`;
  return `${lat} · ${lon}`;
}

/** « 4 naissances · 3 mariages · 2 décès ». */
export function countsLabel(c: { births: number; marriages: number; deaths: number }) {
  const part = (n: number, one: string, many: string) => (n ? `${n} ${n > 1 ? many : one}` : "");
  return [
    part(c.births, "naissance", "naissances"),
    part(c.marriages, "mariage", "mariages"),
    part(c.deaths, "décès", "décès"),
  ]
    .filter(Boolean)
    .join(" · ") || "Aucun événement";
}
