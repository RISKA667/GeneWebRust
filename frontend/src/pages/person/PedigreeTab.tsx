import { useEffect, useState } from "react";
import Avatar from "../../components/Avatar";
import SegmentedControl from "../../components/SegmentedControl";
import { getPedigree, lifespan } from "../../lib/api";
import { personHref } from "../../lib/router";
import type { PedigreeEntry } from "../../types/graphql";

const GENERATION_LABELS = ["", "Personne", "Parents", "Grands-parents", "Arrière-grands-parents", "Trisaïeux"];

/**
 * Arbre ascendant horizontal. Chaque génération est une colonne ; la case
 * Sosa `n` de la génération `g` occupe `2^(G-g)` lignes de la grille, si
 * bien que chaque enfant est centré entre ses deux parents.
 */
export default function PedigreeTab({ personId }: { personId: string }) {
  const [ancestorGenerations, setAncestorGenerations] = useState(3);
  const [entries, setEntries] = useState<PedigreeEntry[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setError(null);
    getPedigree(personId, ancestorGenerations)
      .then((found) => !cancelled && setEntries(found))
      .catch((err) => !cancelled && setError(err instanceof Error ? err.message : "Erreur"));
    return () => {
      cancelled = true;
    };
  }, [personId, ancestorGenerations]);

  const columns = ancestorGenerations + 1;
  const rows = 1 << (columns - 1);
  const bySosa = new Map((entries ?? []).map((e) => [e.sosa, e]));
  const known = Math.max(0, (entries?.length ?? 1) - 1);

  const slots = [];
  for (let g = 1; g <= columns; g++) {
    const first = 1 << (g - 1);
    const span = rows / first;
    for (let i = 0; i < first; i++) {
      const sosa = first + i;
      const entry = bySosa.get(sosa);
      const childKnown = sosa === 1 || bySosa.has(sosa >> 1);
      if (!entry && !childKnown) continue;
      const hasParents = bySosa.has(sosa * 2) || bySosa.has(sosa * 2 + 1) || (!!entry && g < columns);
      slots.push(
        <div
          key={sosa}
          className={[
            "slot",
            sosa === 1 ? "slot-root" : sosa % 2 === 0 ? "slot-father" : "slot-mother",
            entry ? "" : "slot-empty",
            hasParents && g < columns ? "slot-has-parents" : "",
            span === 1 && rows >= 16 ? "slot-compact" : "",
          ].join(" ")}
          style={{ gridColumn: g, gridRow: `${i * span + 1} / span ${span}` }}
        >
          {sosa > 1 && <span className="link link-in" aria-hidden />}
          {hasParents && g < columns && <span className="link link-out" aria-hidden />}
          {entry ? (
            <a
              className="tree-card"
              href={personHref(entry.person.id, "arbre")}
              title={[entry.person.firstName, entry.person.surname, lifespan(entry.person)].filter(Boolean).join(" ")}
            >
              <Avatar
                firstName={entry.person.firstName}
                surname={entry.person.surname}
                sex={entry.person.sex}
                size="sm"
              />
              <span className="tree-card-text">
                <span className="tree-name">
                  <span className="tree-given">{entry.person.firstName}</span>{" "}
                  <span className="tree-family">{entry.person.surname}</span>
                </span>
                <span className="tree-years">{lifespan(entry.person) || "\u00a0"}</span>
              </span>
              <span className="tree-sosa" title="Numéro de Sosa">{sosa}</span>
            </a>
          ) : (
            <span className="tree-card tree-card-empty">
              {sosa % 2 === 0 ? "Père inconnu" : "Mère inconnue"}
            </span>
          )}
        </div>,
      );
    }
  }

  return (
    <section className="panel">
      <div className="panel-header">
        <div>
          <h2>Arbre ascendant</h2>
          <p className="panel-subtitle">
            {entries === null
              ? "Chargement…"
              : known === 0
                ? "Aucun ancêtre connu."
                : `${known} ${known > 1 ? "ancêtres connus" : "ancêtre connu"} sur ${ancestorGenerations} générations`}
          </p>
        </div>
        <SegmentedControl
          size="sm"
          label="Nombre de générations"
          value={ancestorGenerations}
          onChange={setAncestorGenerations}
          segments={[2, 3, 4].map((n) => ({ value: n, label: `${n} gén.` }))}
        />
      </div>
      {error && <p className="form-error">{error}</p>}
      <div className="tree-scroll">
        <div className="tree-labels" style={{ gridTemplateColumns: `repeat(${columns}, minmax(150px, 1fr))` }}>
          {Array.from({ length: columns }, (_, i) => (
            <span key={i}>{GENERATION_LABELS[i + 1] ?? `Génération ${i + 1}`}</span>
          ))}
        </div>
        <div
          className={`tree tree-depth-${columns}`}
          style={{
            gridTemplateColumns: `repeat(${columns}, minmax(150px, 1fr))`,
            gridTemplateRows: `repeat(${rows}, var(--tree-row))`,
          }}
          aria-busy={entries === null}
        >
          {slots}
        </div>
      </div>
    </section>
  );
}
