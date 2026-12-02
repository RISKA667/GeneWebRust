import { useEffect, useRef, useState } from "react";
import { navigate, searchHref, splitQuery } from "../lib/router";
import { useSession } from "../lib/session";
import { BrandMark, PinIcon, SearchIcon } from "./Icons";

function roleLabel(isAdmin: boolean, canWrite: boolean, canReadPrivate: boolean) {
  if (isAdmin) return "Administrateur";
  if (canWrite) return "Rédacteur";
  if (canReadPrivate) return "Lecture seule";
  return "Sans droits";
}

/** Barre de navigation translucide : marque, recherche rapide, compte. */
export default function NavBar() {
  const { session, openLogin, signOut } = useSession();
  const [query, setQuery] = useState("");
  const [menuOpen, setMenuOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!menuOpen) return;
    const close = (event: MouseEvent) => {
      if (!menuRef.current?.contains(event.target as Node)) setMenuOpen(false);
    };
    window.addEventListener("mousedown", close);
    return () => window.removeEventListener("mousedown", close);
  }, [menuOpen]);

  const submit = (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const { surname, firstName } = splitQuery(query);
    if (surname) navigate(searchHref(surname, firstName));
  };

  return (
    <header className="navbar">
      <div className="navbar-inner">
        <a href="#/" className="brand" aria-label="Roglo, accueil">
          <BrandMark />
          <span>Roglo</span>
        </a>

        <a href="#/lieux" className="nav-link">
          <PinIcon width={17} height={17} />
          <span>Lieux</span>
        </a>

        <form className="nav-search" role="search" onSubmit={submit}>
          <SearchIcon width={16} height={16} />
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder="Nom, prénom"
            aria-label="Rechercher une personne (nom puis prénom)"
          />
        </form>

        {session.authenticated ? (
          <div className="account" ref={menuRef}>
            <button
              type="button"
              className="account-button"
              aria-expanded={menuOpen}
              aria-haspopup="menu"
              onClick={() => setMenuOpen((open) => !open)}
            >
              <span className="account-initial" aria-hidden>
                {session.username?.charAt(0).toUpperCase()}
              </span>
              <span className="account-name">{session.username}</span>
            </button>
            {menuOpen && (
              <div className="menu" role="menu">
                <div className="menu-header">
                  <strong>{session.username}</strong>
                  <span>
                    {roleLabel(session.isAdmin, session.canWrite, session.canReadPrivate)}
                  </span>
                </div>
                <button
                  type="button"
                  role="menuitem"
                  className="menu-item danger"
                  onClick={() => {
                    setMenuOpen(false);
                    void signOut();
                  }}
                >
                  Se déconnecter
                </button>
              </div>
            )}
          </div>
        ) : (
          <button type="button" className="button button-tinted button-small" onClick={openLogin}>
            Connexion
          </button>
        )}
      </div>
    </header>
  );
}
