import { useEffect, useMemo, useState } from "react";
import { ChevronRight, PinIcon, SearchIcon } from "../components/Icons";
import MapView, { type MapPoint } from "../components/MapView";
import { countsLabel, getPlaces, placeDetails } from "../lib/api";
import { navigate, placeHref, placesHref } from "../lib/router";
import { useSession } from "../lib/session";
import type { PlaceIndexEntry } from "../types/graphql";

const PAGE = 200;

/** Index de tous les lieux mentionnés dans l'arbre, avec carte. */
export default function PlacesPage({ search }: { search: string }) {
  const { session } = useSession();
  const [text, setText] = useState(search);
  const [entries, setEntries] = useState<PlaceIndexEntry[] | null>(null);
  const [total, setTotal] = useState(0);
  const [error, setError] = useState<string | null>(null);
  const [loadingMore, setLoadingMore] = useState(false);

  useEffect(() => setText(search), [search]);

  useEffect(() => {
    let cancelled = false;
    setEntries(null);
    setError(null);
    getPlaces(search, PAGE, 0)
      .then((page) => {
        if (cancelled) return;
        setEntries(page.entries);
        setTotal(page.total);
      })
      .catch((err) => !cancelled && setError(err instanceof Error ? err.message : "Erreur"));
    return () => {
      cancelled = true;
    };
  }, [search]);

  // Filtrage au fil de la frappe, reflété dans l'adresse (partageable).
  useEffect(() => {
    if (text === search) return;
    const timer = window.setTimeout(() => navigate(placesHref(text.trim())), 250);
    return () => window.clearTimeout(timer);
  }, [text, search]);

  const loadMore = async () => {
    if (!entries) return;
    setLoadingMore(true);
    try {
      const page = await getPlaces(search, PAGE, entries.length);
      setEntries([...entries, ...page.entries]);
    } finally {
      setLoadingMore(false);
    }
  };

  const points: MapPoint[] = useMemo(
    () =>
      (entries ?? [])
        .filter((e) => e.place.latitude != null && e.place.longitude != null)
        .map((e) => ({
          id: e.place.id,
          latitude: e.place.latitude as number,
          longitude: e.place.longitude as number,
          label: `${e.place.name} — ${countsLabel(e)}`,
          href: placeHref(e.place.id),
          weight: e.total,
        })),
    [entries],
  );
  const located = points.length;

  return (
    <div className="places">
      <section className="hero hero-left">
        <h1>Lieux</h1>
        <p className="hero-subtitle">
          {entries === null
            ? "Chargement…"
            : `${total} ${total > 1 ? "lieux mentionnés" : "lieu mentionné"} dans l'arbre${
                search ? ` pour « ${search} »` : ""
              } · ${located} ${located > 1 ? "géolocalisés" : "géolocalisé"} sur cette page`}
        </p>
        <div className="input-with-icon places-search">
          <SearchIcon width={16} height={16} />
          <input
            type="search"
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder="Filtrer les lieux (commune, département…)"
            aria-label="Filtrer les lieux"
          />
        </div>
      </section>

      {error && <p className="form-error">{error}</p>}

      {located > 0 && (
        <section className="panel map-panel">
          <MapView points={points} height={380} label="Carte des lieux de l'arbre" />
        </section>
      )}

      {entries && entries.length === 0 && (
        <div className="empty">
          <h2>Aucun lieu</h2>
          <p>{search ? `Aucun lieu ne correspond à « ${search} ».` : "Aucun lieu n'est encore renseigné."}</p>
        </div>
      )}

      {entries && entries.length > 0 && (
        <section className="results">
          <h2 className="list-heading">Index alphabétique</h2>
          <ul className="list">
            {entries.map((e) => {
              const details = placeDetails(e.place);
              return (
                <li key={e.place.id}>
                  <a className="row" href={placeHref(e.place.id)}>
                    <span className={e.place.latitude == null ? "place-icon muted" : "place-icon"}>
                      <PinIcon width={18} height={18} />
                    </span>
                    <span className="row-text">
                      <span className="row-title">{e.place.name}</span>
                      <span className="row-detail">
                        {[details, countsLabel(e)].filter(Boolean).join(" · ")}
                      </span>
                    </span>
                    {e.place.latitude == null && session.canWrite && (
                      <span className="badge badge-muted">Sans coordonnées</span>
                    )}
                    <ChevronRight className="row-chevron" width={18} height={18} />
                  </a>
                </li>
              );
            })}
          </ul>
          {entries.length < total && (
            <div className="load-more">
              <button
                type="button"
                className="button button-tinted"
                onClick={() => void loadMore()}
                disabled={loadingMore}
              >
                {loadingMore ? "Chargement…" : `Afficher plus (${total - entries.length} restants)`}
              </button>
            </div>
          )}
        </section>
      )}
    </div>
  );
}
