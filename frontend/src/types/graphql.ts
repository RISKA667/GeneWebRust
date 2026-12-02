// Valeurs de l'énumération GraphQL `SexGql` (async-graphql les expose en MAJUSCULES).
export type Sex = "MALE" | "FEMALE" | "UNKNOWN";

export interface DateSummary {
  /** « 12 mars 1850 », « vers 1850 »… */
  display: string;
  /** « le 12 mars 1850 », « en 1850 »… (à insérer dans une phrase) */
  phrase: string;
  year: number;
}

export interface EventSummary {
  date: DateSummary | null;
  place: string | null;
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

export interface RelationshipPayload {
  degree: number;
  description: string;
  person1: string;
  person2: string;
}
