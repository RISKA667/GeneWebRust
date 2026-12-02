import { useEffect, useState } from "react";
import PersonRow from "../../components/PersonRow";
import { eventSentence, fullName, getFamily } from "../../lib/api";
import type { PersonFamily, PersonSummary } from "../../types/graphql";

function parentLabel(p: PersonSummary) {
  return p.sex === "MALE" ? "Père" : p.sex === "FEMALE" ? "Mère" : "Parent";
}

function childLabel(p: PersonSummary) {
  return p.sex === "MALE" ? "Fils" : p.sex === "FEMALE" ? "Fille" : "Enfant";
}

function siblingLabel(p: PersonSummary) {
  return p.sex === "MALE" ? "Frère" : p.sex === "FEMALE" ? "Sœur" : "Frère ou sœur";
}

function Section({ title, empty, children }: { title: string; empty: string; children: React.ReactNode[] }) {
  return (
    <section className="group">
      <h3 className="list-heading">{title}</h3>
      {children.length > 0 ? <ul className="list">{children}</ul> : <p className="list-empty">{empty}</p>}
    </section>
  );
}

export default function FamilyTab({ personId }: { personId: string }) {
  const [family, setFamily] = useState<PersonFamily | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setFamily(null);
    setError(null);
    getFamily(personId)
      .then((f) => !cancelled && setFamily(f))
      .catch((err) => !cancelled && setError(err instanceof Error ? err.message : "Erreur"));
    return () => {
      cancelled = true;
    };
  }, [personId]);

  if (error) return <p className="form-error">{error}</p>;
  if (!family) return <p className="panel-subtitle">Chargement…</p>;

  return (
    <div className="family">
      <Section title="Parents" empty="Aucun parent connu.">
        {family.parents.map((p) => (
          <PersonRow key={p.id} person={p} detail={parentLabel(p)} />
        ))}
      </Section>

      {family.unions.length === 0 ? (
        <Section title="Union" empty="Aucune union connue.">{[]}</Section>
      ) : (
        family.unions.map((union, index) => (
          <section className="group" key={union.familyId}>
            <h3 className="list-heading">
              {family.unions.length > 1 ? `Union ${index + 1}` : "Union"}
              {union.spouse && <span className="list-heading-detail"> avec {fullName(union.spouse)}</span>}
            </h3>
            {union.marriage && (union.marriage.date || union.marriage.place) && (
              <p className="union-marriage">{eventSentence("Mariage", union.marriage)}</p>
            )}
            <ul className="list">
              {union.spouse && <PersonRow person={union.spouse} detail="Conjoint" />}
              {union.children.map((c) => (
                <PersonRow key={c.id} person={c} detail={childLabel(c)} />
              ))}
              {!union.spouse && union.children.length === 0 && (
                <li className="row row-static">Conjoint et enfants non renseignés</li>
              )}
            </ul>
          </section>
        ))
      )}

      <Section title="Frères et sœurs" empty="Aucun frère ni sœur connu.">
        {family.siblings.map((p) => (
          <PersonRow key={p.id} person={p} detail={siblingLabel(p)} />
        ))}
      </Section>
    </div>
  );
}
