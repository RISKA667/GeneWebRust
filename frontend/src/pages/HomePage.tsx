import { useEffect, useState } from "react";
import PersonRow from "../components/PersonRow";
import { SearchIcon } from "../components/Icons";
import { searchPersons } from "../lib/api";
import { navigate, searchHref } from "../lib/router";
import type { PersonSummary } from "../types/graphql";

interface HomePageProps {
  surname: string;
  firstName: string;
}

export default function HomePage({ surname, firstName }: HomePageProps) {
  const [nom, setNom] = useState(surname);
  const [prenom, setPrenom] = useState(firstName);
  const [results, setResults] = useState<PersonSummary[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const hasQuery = Boolean(surname || firstName);

  useEffect(() => {
    setNom(surname);
    setPrenom(firstName);
    if (!surname && !firstName) {
      setResults(null);
      return;
    }
    let cancelled = false;
    setResults(null);
    setError(null);
    searchPersons(surname, firstName)
      .then((found) => !cancelled && setResults(found))
      .catch((err) => !cancelled && setError(err instanceof Error ? err.message : "Erreur"));
    return () => {
      cancelled = true;
    };
  }, [surname, firstName]);

  const submit = (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    navigate(searchHref(nom.trim(), prenom.trim()));
  };

  const query = [firstName, surname].filter(Boolean).join(" ");

  return (
    <div className={hasQuery ? "home home-compact" : "home"}>
      <section className="hero">
        {!hasQuery && <p className="eyebrow">Généalogie collaborative</p>}
        <h1>{hasQuery ? "Recherche" : "Explorez votre histoire familiale."}</h1>
        {!hasQuery && (
          <p className="hero-subtitle">
            Retrouvez vos ancêtres, parcourez leur arbre et découvrez les liens qui vous unissent.
          </p>
        )}
        <form className="search-card" onSubmit={submit} role="search">
          <label className="search-field">
            <span>Nom</span>
            <input
              value={nom}
              onChange={(e) => setNom(e.target.value)}
              placeholder="Martin"
              autoComplete="off"
            />
          </label>
          <span className="search-divider" aria-hidden />
          <label className="search-field">
            <span>Prénom</span>
            <input
              value={prenom}
              onChange={(e) => setPrenom(e.target.value)}
              placeholder="Facultatif"
              autoComplete="off"
            />
          </label>
          <button
            type="submit"
            className="button button-primary search-submit"
            disabled={!nom.trim() && !prenom.trim()}
          >
            <SearchIcon width={18} height={18} />
            <span>Rechercher</span>
          </button>
        </form>
      </section>

      {hasQuery && (
        <section className="results" aria-live="polite">
          {error ? (
            <p className="form-error">{error}</p>
          ) : results === null ? (
            <ul className="list" aria-busy="true">
              {[0, 1, 2].map((i) => (
                <li key={i} className="row skeleton-row">
                  <span className="skeleton skeleton-avatar" />
                  <span className="skeleton skeleton-text" />
                </li>
              ))}
            </ul>
          ) : results.length === 0 ? (
            <div className="empty">
              <h2>Aucun résultat</h2>
              <p>Personne ne correspond à « {query} ». Vérifiez l'orthographe ou essayez le nom seul.</p>
            </div>
          ) : (
            <>
              <h2 className="list-heading">
                {results.length} {results.length > 1 ? "personnes" : "personne"} pour « {query} »
                {results.length === 50 && " (50 premiers résultats)"}
              </h2>
              <ul className="list">
                {results.map((person) => (
                  <PersonRow key={person.id} person={person} />
                ))}
              </ul>
            </>
          )}
        </section>
      )}
    </div>
  );
}
