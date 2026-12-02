import { graphqlRequest } from "./graphqlClient";
import type {
  PedigreeEntry,
  PersonDetails,
  PersonFamily,
  PersonSummary,
  RelationshipPayload,
} from "../types/graphql";

const SUMMARY = "id firstName surname surnamePrefix sex public";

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
    query: `query Person($id: ID!) { person(id: $id) { ${SUMMARY} nicknames notes } }`,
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
        unions { familyId spouse { ${SUMMARY} } children { ${SUMMARY} } }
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

/** Nom affiché : « Prénom de NOM ». */
export function fullName(p: Pick<PersonSummary, "firstName" | "surname" | "surnamePrefix">) {
  return [p.firstName, p.surnamePrefix, p.surname].filter(Boolean).join(" ");
}
