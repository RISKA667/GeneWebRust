import { useEffect, useState } from "react";
import PersonPicker from "../../components/PersonPicker";
import { fullName, getConsanguinity, getRelationship } from "../../lib/api";
import { personHref } from "../../lib/router";

function capitalize(text: string) {
  return text.charAt(0).toUpperCase() + text.slice(1);
}
import type { PersonDetails, PersonSummary, RelationshipPayload } from "../../types/graphql";

/** Repères usuels du coefficient de consanguinité. */
const REFERENCES = [
  { value: 0.015625, label: "Enfant de cousins issus de germains" },
  { value: 0.0625, label: "Enfant de cousins germains" },
  { value: 0.125, label: "Enfant de demi-frère et demi-sœur" },
  { value: 0.25, label: "Enfant de frère et sœur" },
];

const percent = new Intl.NumberFormat("fr-FR", {
  style: "percent",
  minimumFractionDigits: 2,
  maximumFractionDigits: 2,
});

function interpretation(f: number) {
  if (f === 0) return "Aucun ancêtre commun connu entre les parents.";
  const closest = REFERENCES.reduce((best, r) =>
    Math.abs(Math.log(r.value / f)) < Math.abs(Math.log(best.value / f)) ? r : best,
  );
  return `Ordre de grandeur comparable : ${closest.label.toLowerCase()} (${percent.format(closest.value)}).`;
}

export default function AnalysesTab({ person }: { person: PersonDetails }) {
  const [coefficient, setCoefficient] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [other, setOther] = useState<PersonSummary | null>(null);
  const [relation, setRelation] = useState<RelationshipPayload | null | undefined>(undefined);
  const [relationError, setRelationError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    getConsanguinity(person.id)
      .then((value) => !cancelled && setCoefficient(value))
      .catch((err) => !cancelled && setError(err instanceof Error ? err.message : "Erreur"));
    return () => {
      cancelled = true;
    };
  }, [person.id]);

  useEffect(() => {
    setRelation(undefined);
    setRelationError(null);
    if (!other) return;
    let cancelled = false;
    getRelationship(person.id, other.id)
      .then((r) => !cancelled && setRelation(r))
      .catch((err) => !cancelled && setRelationError(err instanceof Error ? err.message : "Erreur"));
    return () => {
      cancelled = true;
    };
  }, [person.id, other]);

  const scale = 0.25;
  return (
    <div className="analyses">
      <section className="panel">
        <h2>Consanguinité</h2>
        <p className="panel-subtitle">
          Probabilité que deux gènes de {person.firstName} soient hérités d'un même ancêtre.
        </p>
        {error ? (
          <p className="form-error">{error}</p>
        ) : (
          <>
            <p className="stat">{coefficient === null ? "—" : percent.format(coefficient)}</p>
            <div className="meter" aria-hidden>
              <span
                className="meter-fill"
                style={{ width: `${Math.min(1, (coefficient ?? 0) / scale) * 100}%` }}
              />
              {REFERENCES.map((r) => (
                <span key={r.value} className="meter-tick" style={{ left: `${(r.value / scale) * 100}%` }} />
              ))}
            </div>
            <div className="meter-scale" aria-hidden>
              <span>0 %</span>
              <span>25 %</span>
            </div>
            {coefficient !== null && <p className="stat-caption">{interpretation(coefficient)}</p>}
          </>
        )}
      </section>

      <section className="panel">
        <h2>Lien de parenté</h2>
        <p className="panel-subtitle">Choisissez une autre personne pour mesurer la distance qui la sépare de {fullName(person)}.</p>
        <PersonPicker value={other} onChange={setOther} excludeId={person.id} />
        {relationError && <p className="form-error">{relationError}</p>}
        {other && relation === undefined && !relationError && <p className="panel-subtitle">Calcul…</p>}
        {other && relation === null && (
          <p className="relation-result">Aucun lien trouvé dans l'arbre.</p>
        )}
        {other && relation && (
          <div className="relation">
            <div className="relation-result">
              <span className="relation-degree" title="Degré civil">
                {relation.degree}
              </span>
              <span>
                <strong className="relation-label">{capitalize(relation.label)}</strong>
                <span className="panel-subtitle">{relation.description}.</span>
              </span>
            </div>
            <dl className="relation-facts">
              <div>
                <dt>Degré civil</dt>
                <dd>{relation.degree}</dd>
              </div>
              <div>
                <dt>Degré canonique</dt>
                <dd>{relation.links[0].canonicalDegree}</dd>
              </div>
              {relation.kinship !== null && (
                <div>
                  <dt>Coefficient de parenté</dt>
                  <dd>{percent.format(relation.kinship)}</dd>
                </div>
              )}
            </dl>
            {relation.links[0].commonAncestors.length > 0 && (
              <p className="relation-via">
                Par {relation.links[0].commonAncestors.length > 1 ? "les ancêtres communs" : "l'ancêtre commun"}{" "}
                {relation.links[0].commonAncestors.map((a, i) => (
                  <span key={a.id}>
                    {i > 0 && " et "}
                    <a href={personHref(a.id)}>{fullName(a)}</a>
                  </span>
                ))}
                {relation.links[0].half && " (demi-lien : deux unions différentes)"}.
              </p>
            )}
            {relation.links.length > 1 && (
              <div className="relation-more">
                <h4>Autres liens (implexe)</h4>
                <ul>
                  {relation.links.slice(1).map((link, i) => (
                    <li key={i}>
                      {capitalize(link.label)} · degré {link.civilDegree}
                      {link.commonAncestors.length > 0 &&
                        ` · par ${link.commonAncestors.map((a) => fullName(a)).join(" et ")}`}
                    </li>
                  ))}
                </ul>
              </div>
            )}
          </div>
        )}
      </section>
    </div>
  );
}
