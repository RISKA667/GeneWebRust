import { useEffect, useState } from "react";
import EventEditor from "../../components/EventEditor";
import {
  agree,
  clearMarriage,
  clearPersonEvent,
  fullName,
  getFamily,
  setMarriage,
  setPersonEvent,
} from "../../lib/api";
import { personHref, placeHref } from "../../lib/router";
import { useSession } from "../../lib/session";
import type { EventDetails, EventInput, PersonDetails, UnionSummary } from "../../types/graphql";

interface TimelineItem {
  key: string;
  kind: "birth" | "marriage" | "death";
  title: string;
  event: EventDetails | null;
  spouse?: UnionSummary["spouse"];
  save: (input: EventInput) => Promise<void>;
  clear: () => Promise<void>;
}

function EventBody({ event }: { event: EventDetails }) {
  return (
    <>
      {event.date && <p className="event-date">{event.date.display}</p>}
      {event.place && (
        <p className="event-place">
          <a href={placeHref(event.place.id)}>{event.place.name}</a>
        </p>
      )}
      {event.notes && <p className="event-notes">{event.notes}</p>}
      {event.sources.length > 0 && (
        <div className="event-sources">
          <h4>{event.sources.length > 1 ? `${event.sources.length} sources` : "Source"}</h4>
          <ol>
            {event.sources.map((s) => (
              <li key={s.id}>
                <span className="source-title">{s.title}</span>
                {[s.publicationInfo, s.repository, s.author].filter(Boolean).length > 0 && (
                  <span className="source-meta">
                    {[s.publicationInfo, s.repository, s.author].filter(Boolean).join(" · ")}
                  </span>
                )}
              </li>
            ))}
          </ol>
        </div>
      )}
    </>
  );
}

export default function EventsTab({ person, onChanged }: { person: PersonDetails; onChanged: () => void }) {
  const { session } = useSession();
  const [unions, setUnions] = useState<UnionSummary[] | null>(null);
  const [familyError, setFamilyError] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [reload, setReload] = useState(0);

  useEffect(() => {
    let cancelled = false;
    getFamily(person.id)
      .then((f) => {
        if (cancelled) return;
        setUnions(f.unions);
        setFamilyError(null);
      })
      .catch((err) => {
        if (cancelled) return;
        setUnions([]);
        setFamilyError(err instanceof Error ? err.message : "Erreur");
      });
    return () => {
      cancelled = true;
    };
  }, [person.id, reload]);

  const done = () => {
    setEditing(null);
    setReload((n) => n + 1);
    onChanged();
  };

  const items: TimelineItem[] = [
    {
      key: "birth",
      kind: "birth",
      title: "Naissance",
      event: person.birth,
      save: (i) => setPersonEvent(person.id, "BIRTH", i).then(done),
      clear: () => clearPersonEvent(person.id, "BIRTH").then(done),
    },
    ...(unions ?? []).map((union, index) => ({
      key: `marriage-${union.familyId}`,
      kind: "marriage" as const,
      title: (unions ?? []).length > 1 ? `Mariage ${index + 1}` : "Mariage",
      event: union.marriage,
      spouse: union.spouse,
      save: (i: EventInput) => setMarriage(union.familyId, i).then(done),
      clear: () => clearMarriage(union.familyId).then(done),
    })),
    {
      key: "death",
      kind: "death",
      title: "Décès",
      event: person.death,
      save: (i) => setPersonEvent(person.id, "DEATH", i).then(done),
      clear: () => clearPersonEvent(person.id, "DEATH").then(done),
    },
  ];

  return (
    <section className="panel">
      <div className="panel-header">
        <div>
          <h2>Événements</h2>
          <p className="panel-subtitle">
            Naissance, mariages et décès de {person.firstName}, avec leurs sources.
          </p>
        </div>
      </div>
      {familyError && (
        <p className="form-error" role="alert">
          Mariages indisponibles : {familyError}
        </p>
      )}
      <ol className="timeline">
        {items.map((item) => (
          <li key={item.key} className={`timeline-item timeline-${item.kind}`}>
            <span className="timeline-dot" aria-hidden />
            {editing === item.key ? (
              <EventEditor
                title={item.title}
                initial={item.event}
                onSave={item.save}
                onDelete={item.event ? item.clear : undefined}
                onCancel={() => setEditing(null)}
              />
            ) : (
              <div className="timeline-card">
                <div className="timeline-head">
                  <h3>
                    {item.title}
                    {item.spouse && (
                      <span className="timeline-spouse">
                        {" "}avec <a href={personHref(item.spouse.id)}>{fullName(item.spouse)}</a>
                      </span>
                    )}
                  </h3>
                  {session.canWrite && (
                    <button
                      type="button"
                      className="button button-plain button-small"
                      onClick={() => setEditing(item.key)}
                    >
                      {item.event ? "Modifier" : "Ajouter"}
                    </button>
                  )}
                </div>
                {item.event ? (
                  <EventBody event={item.event} />
                ) : (
                  <p className="event-missing">
                    {item.kind === "death"
                      ? `Aucun décès renseigné${person.birth?.date && person.birth.date.year > new Date().getFullYear() - 110 ? ` (peut-être ${agree(person.sex, "vivant", "vivante")})` : ""}.`
                      : "Non renseigné."}
                  </p>
                )}
              </div>
            )}
          </li>
        ))}
      </ol>
    </section>
  );
}
