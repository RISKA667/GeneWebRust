import { useEffect, useState } from "react";
import LoginPanel from "./components/LoginPanel";
import PersonDetails from "./components/PersonDetails";
import PersonSearch from "./components/PersonSearch";
import RelationshipInspector from "./components/RelationshipInspector";
import { ANONYMOUS, fetchSession, type Session } from "./lib/auth";

export default function App() {
  const [session, setSession] = useState<Session>(ANONYMOUS);
  // Incrémenté à chaque connexion/déconnexion : les panneaux sont remontés
  // pour recharger les données avec les nouveaux droits.
  const [sessionVersion, setSessionVersion] = useState(0);
  const [selectedPersonId, setSelectedPersonId] = useState<string | null>(null);
  const [privacyOverrides, setPrivacyOverrides] = useState<Record<string, boolean>>({});

  useEffect(() => {
    fetchSession()
      .then(setSession)
      .catch(() => setSession(ANONYMOUS));
  }, []);

  const handleSessionChange = (next: Session | null) => {
    setSession(next ?? ANONYMOUS);
    setSessionVersion((v) => v + 1);
    setPrivacyOverrides({});
    setSelectedPersonId(null);
  };

  const handlePrivacyChange = (id: string, isPublic: boolean) =>
    setPrivacyOverrides((current) => ({ ...current, [id]: isPublic }));

  return (
    <div className="app-shell">
      <header>
        <div>
          <p className="beta">alpha</p>
          <h1>Roglo Admin Portal</h1>
          <p className="muted">
            Explore les personnes exposées par l'API GraphQL et pilote les
            changements de confidentialité.
          </p>
        </div>
        <LoginPanel session={session} onSessionChange={handleSessionChange} />
      </header>
      <main className="panels" key={sessionVersion}>
        <section className="panel">
          <PersonSearch
            selectedPersonId={selectedPersonId}
            onSelect={setSelectedPersonId}
            privacyOverrides={privacyOverrides}
          />
        </section>
        <section className="panel">
          <PersonDetails
            personId={selectedPersonId}
            canEdit={session.canWrite}
            onPrivacyChange={handlePrivacyChange}
          />
          <RelationshipInspector basePersonId={selectedPersonId} />
        </section>
      </main>
    </div>
  );
}
