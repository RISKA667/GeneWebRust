import { useCallback, useEffect, useMemo, useState } from "react";
import LoginSheet from "./components/LoginSheet";
import NavBar from "./components/NavBar";
import { ANONYMOUS, fetchSession, logout, type Session } from "./lib/auth";
import { useRoute } from "./lib/router";
import { SessionContext } from "./lib/session";
import HomePage from "./pages/HomePage";
import PersonPage from "./pages/PersonPage";
import PlacePage from "./pages/PlacePage";
import PlacesPage from "./pages/PlacesPage";

export default function App() {
  const route = useRoute();
  const [session, setSession] = useState<Session>(ANONYMOUS);
  const [version, setVersion] = useState(0);
  const [loginOpen, setLoginOpen] = useState(false);

  useEffect(() => {
    fetchSession()
      .then(setSession)
      .catch(() => setSession(ANONYMOUS));
  }, []);

  const changeSession = useCallback((next: Session) => {
    setSession(next);
    setVersion((v) => v + 1);
  }, []);

  const contextValue = useMemo(
    () => ({
      session,
      version,
      openLogin: () => setLoginOpen(true),
      signOut: async () => {
        await logout();
        changeSession(ANONYMOUS);
      },
    }),
    [session, version, changeSession],
  );

  return (
    <SessionContext.Provider value={contextValue}>
      <NavBar />
      <main className="page" key={version}>
        {route.name === "person" ? (
          <PersonPage id={route.id} tab={route.tab} />
        ) : route.name === "places" ? (
          <PlacesPage search={route.search} />
        ) : route.name === "place" ? (
          <PlacePage id={route.id} />
        ) : (
          <HomePage surname={route.surname} firstName={route.firstName} />
        )}
      </main>
      <footer className="footer">
        Roglo · base généalogique collaborative · moteur GeneWeb en Rust
      </footer>
      {loginOpen && (
        <LoginSheet
          onClose={() => setLoginOpen(false)}
          onSignedIn={(next) => {
            setLoginOpen(false);
            changeSession(next);
          }}
        />
      )}
    </SessionContext.Provider>
  );
}
