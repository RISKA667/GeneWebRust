// Valeurs de l'énumération GraphQL `SexGql` (async-graphql les expose en MAJUSCULES).
export type Sex = "MALE" | "FEMALE" | "UNKNOWN";

export interface PersonSummary {
  id: string;
  firstName: string;
  surname: string;
  surnamePrefix?: string | null;
  sex: Sex;
  public: boolean;
}

export interface PersonDetails extends PersonSummary {
  nicknames: string[];
  notes?: string | null;
}

export interface PedigreeEntry {
  sosa: number;
  generation: number;
  person: PersonSummary;
}

export interface UnionSummary {
  familyId: string;
  spouse: PersonSummary | null;
  children: PersonSummary[];
}

export interface PersonFamily {
  parents: PersonSummary[];
  unions: UnionSummary[];
  siblings: PersonSummary[];
}

export interface RelationshipPayload {
  degree: number;
  description: string;
  person1: string;
  person2: string;
}
