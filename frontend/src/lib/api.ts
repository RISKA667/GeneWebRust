import { graphqlRequest } from "./graphqlClient";
import type {
  EventInput,
  EventSummary,
  PedigreeEntry,
  PersonDetails,
  PersonFamily,
  PersonSummary,
  RelationshipPayload,
} from "../types/graphql";

const BRIEF_EVENT = "date { display phrase year } place";
const SUMMARY = `id firstName surname surnamePrefix sex public birth { ${BRIEF_EVENT} } death { ${BRIEF_EVENT} }`;
const FULL_EVENT = `id ${BRIEF_EVENT} notes sources { id title author publicationInfo repository notes }`;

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
      calculateRelationship(person1Id: $a, person2Id: $b) { person1 person2 degree description }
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
    place: input.place.trim() || null,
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
  return [verb, event.date?.phrase, event.place ? `à ${event.place}` : ""].filter(Boolean).join(" ");
}

/** Nom affiché : « Prénom de NOM ». */
export function fullName(p: Pick<PersonSummary, "firstName" | "surname" | "surnamePrefix">) {
  return [p.firstName, p.surnamePrefix, p.surname].filter(Boolean).join(" ");
}
