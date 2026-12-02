import { useEffect, useState } from "react";
import Avatar from "../components/Avatar";
import { CalendarIcon, ChartIcon, LockIcon, PeopleIcon, TreeIcon } from "../components/Icons";
import SegmentedControl from "../components/SegmentedControl";
import Switch from "../components/Switch";
import { agree, eventSentence, fullName, getPerson, setPrivacy } from "../lib/api";
import { personHref, type PersonTab } from "../lib/router";
import { useSession } from "../lib/session";
import type { PersonDetails } from "../types/graphql";
import AnalysesTab from "./person/AnalysesTab";
import EventsTab from "./person/EventsTab";
import FamilyTab from "./person/FamilyTab";
import PedigreeTab from "./person/PedigreeTab";

const SEX_LABEL = { MALE: "Homme", FEMALE: "Femme", UNKNOWN: "Sexe inconnu" } as const;

export default function PersonPage({ id, tab }: { id: string; tab: PersonTab }) {
  const { session } = useSession();
  const [person, setPerson] = useState<PersonDetails | null | undefined>(undefined);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [reload, setReload] = useState(0);

  useEffect(() => {
    let cancelled = false;
    if (reload === 0) setPerson(undefined);
    setError(null);
    getPerson(id)
      .then((p) => !cancelled && setPerson(p))
      .catch((err) => !cancelled && setError(err instanceof Error ? err.message : "Erreur"));
    return () => {
      cancelled = true;
    };
  }, [id, reload]);

  useEffect(() => setReload(0), [id]);

  if (error) {
    return <div className="empty"><h2>Fiche indisponible</h2><p>{error}</p></div>;
  }
  if (person === undefined) {
    return (
      <div className="profile-card" aria-busy="true">
        <span className="skeleton skeleton-avatar-xl" />
        <span className="skeleton skeleton-title" />
      </div>
    );
  }
  if (person === null) {
    return (
      <div className="empty">
        <h2>Fiche introuvable</h2>
        <p>
          Cette personne n'existe pas ou sa fiche est privée.
          {!session.authenticated && " Les wizards peuvent se connecter pour la consulter."}
        </p>
        <a className="button button-tinted" href="#/">Retour à la recherche</a>
      </div>
    );
  }

  const togglePrivacy = async (makePublic: boolean) => {
    setSaving(true);
    setError(null);
    try {
      const value = await setPrivacy(person.id, makePublic);
      setPerson({ ...person, public: value });
    } catch (err) {
      setError(err instanceof Error ? err.message : "Modification impossible");
    } finally {
      setSaving(false);
    }
  };

  return (
    <article className="person">
      <header className="profile-card">
        <Avatar firstName={person.firstName} surname={person.surname} sex={person.sex} size="xl" />
        <div className="profile-text">
          <h1>
            <span className="given-name">{person.firstName}</span>{" "}
            <span className="family-name">
              {[person.surnamePrefix, person.surname].filter(Boolean).join(" ")}
            </span>
          </h1>
          {(person.birth || person.death) && (
            <p className="profile-life">
              {[
                eventSentence(agree(person.sex, "Né", "Née"), person.birth),
                eventSentence(agree(person.sex, "Décédé", "Décédée"), person.death),
              ]
                .filter(Boolean)
                .map((sentence) => (
                  <span key={sentence}>{sentence}</span>
                ))}
            </p>
          )}
          <p className="profile-meta">
            <span>{SEX_LABEL[person.sex]}</span>
            {person.nicknames.length > 0 && <span>dit {person.nicknames.join(", ")}</span>}
            {!person.public && (
              <span className="badge badge-private">
                <LockIcon width={13} height={13} /> Fiche privée
              </span>
            )}
          </p>
          {person.notes && <p className="profile-notes">{person.notes}</p>}
        </div>
        {session.canWrite && (
          <div className="profile-actions">
            <span id="public-label">Fiche publique</span>
            <Switch
              checked={person.public}
              onChange={(value) => void togglePrivacy(value)}
              disabled={saving}
              label={`Fiche publique de ${fullName(person)}`}
            />
          </div>
        )}
      </header>

      <nav className="tabs">
        <SegmentedControl
          label="Sections de la fiche"
          value={tab}
          segments={[
            { value: "evenements", href: personHref(id, "evenements"), label: <><CalendarIcon width={17} height={17} /> Événements</> },
            { value: "arbre", href: personHref(id, "arbre"), label: <><TreeIcon width={17} height={17} /> Arbre</> },
            { value: "famille", href: personHref(id, "famille"), label: <><PeopleIcon width={17} height={17} /> Famille</> },
            { value: "analyses", href: personHref(id, "analyses"), label: <><ChartIcon width={17} height={17} /> Analyses</> },
          ]}
        />
      </nav>

      {tab === "evenements" && (
        <EventsTab person={person} onChanged={() => setReload((n) => n + 1)} />
      )}
      {tab === "arbre" && <PedigreeTab personId={id} />}
      {tab === "famille" && <FamilyTab personId={id} />}
      {tab === "analyses" && <AnalysesTab person={person} />}
    </article>
  );
}
