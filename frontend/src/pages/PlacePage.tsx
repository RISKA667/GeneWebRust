import { useEffect, useMemo, useState } from "react";
import { PinIcon } from "../components/Icons";
import MapView from "../components/MapView";
import PlacePicker, { type PlaceChoice } from "../components/PlacePicker";
import {
  formatCoordinates,
  fullName,
  geocodePlace,
  getPlace,
  lifespan,
  mergePlaces,
  placeDetails,
  updatePlace,
} from "../lib/api";
import { navigate, personHref, placeHref } from "../lib/router";
import { useSession } from "../lib/session";
import type { GeocodeCandidate, Place, PlaceDetails, PlaceInput } from "../types/graphql";

const KIND_LABEL = { BIRTH: "Naissance", MARRIAGE: "Mariage", DEATH: "Décès" } as const;

function toInput(place: Place): PlaceInput {
  return {
    name: place.name,
    locality: place.locality,
    city: place.city,
    county: place.county,
    state: place.state,
    country: place.country,
    latitude: place.latitude,
    longitude: place.longitude,
    coordinatesSource: place.coordinatesSource,
    externalRef: place.externalRef,
    notes: place.notes,
  };
}

/** Saisie d'un nombre décimal, virgule ou point. `undefined` si invalide. */
function parseDecimal(text: string): number | null | undefined {
  const t = text.trim().replace(",", ".");
  if (!t) return null;
  const n = Number(t);
  return Number.isFinite(n) ? n : undefined;
}

function PlaceEditor({
  place,
  geocoderEnabled,
  onSaved,
  onCancel,
}: {
  place: Place;
  geocoderEnabled: boolean;
  onSaved: (place: Place) => void;
  onCancel: () => void;
}) {
  const [input, setInput] = useState<PlaceInput>(toInput(place));
  const [lat, setLat] = useState(place.latitude?.toString() ?? "");
  const [lon, setLon] = useState(place.longitude?.toString() ?? "");
  const [query, setQuery] = useState(place.name);
  const [candidates, setCandidates] = useState<GeocodeCandidate[] | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const set = (patch: Partial<PlaceInput>) => setInput((i) => ({ ...i, ...patch }));

  const search = async () => {
    setPending(true);
    setError(null);
    try {
      setCandidates(await geocodePlace(query));
    } catch (err) {
      setError(err instanceof Error ? err.message : "Recherche impossible");
    } finally {
      setPending(false);
    }
  };

  const apply = (c: GeocodeCandidate) => {
    set({
      locality: c.locality ?? input.locality,
      city: c.city ?? input.city,
      county: c.county ?? input.county,
      state: c.state ?? input.state,
      country: c.country ?? input.country,
      coordinatesSource: "NOMINATIM",
      externalRef: c.externalRef,
    });
    setLat(c.latitude.toString());
    setLon(c.longitude.toString());
    setCandidates(null);
  };

  const save = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const latitude = parseDecimal(lat);
    const longitude = parseDecimal(lon);
    if (latitude === undefined || longitude === undefined) {
      setError("Coordonnées : nombres décimaux attendus (ex. 45.757814)");
      return;
    }
    const manual = latitude !== place.latitude || longitude !== place.longitude;
    setPending(true);
    setError(null);
    try {
      onSaved(
        await updatePlace(place.id, {
          ...input,
          latitude,
          longitude,
          // Coordonnées retouchées à la main après un géocodage : saisie manuelle.
          coordinatesSource:
            input.coordinatesSource === "NOMINATIM" && manual && input.externalRef === place.externalRef
              ? "MANUAL"
              : input.coordinatesSource,
        }),
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : "Enregistrement impossible");
      setPending(false);
    }
  };

  const field = (key: keyof PlaceInput, label: string, placeholder = "") => (
    <label className="field">
      <span>{label}</span>
      <input
        value={(input[key] as string | null | undefined) ?? ""}
        onChange={(e) => set({ [key]: e.target.value } as Partial<PlaceInput>)}
        placeholder={placeholder}
        autoComplete="off"
      />
    </label>
  );

  return (
    <form className="editor" onSubmit={save}>
      <h3>Modifier le lieu</h3>
      {geocoderEnabled && (
        <div className="geocode">
          <div className="geocode-bar">
            <input
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              aria-label="Rechercher les coordonnées"
              placeholder="Rechercher sur OpenStreetMap"
            />
            <button type="button" className="button button-tinted button-small" onClick={() => void search()} disabled={pending || !query.trim()}>
              Rechercher les coordonnées
            </button>
          </div>
          {candidates && (
            <ul className="geocode-list">
              {candidates.length === 0 && <li className="row-detail">Aucun résultat.</li>}
              {candidates.map((c) => (
                <li key={`${c.externalRef}-${c.latitude}`}>
                  <button type="button" onClick={() => apply(c)}>
                    <span className="row-title">{c.label}</span>
                    <span className="row-detail">{formatCoordinates(c.latitude, c.longitude)}</span>
                  </button>
                </li>
              ))}
            </ul>
          )}
        </div>
      )}
      <div className="field-group">
        {field("name", "Nom affiché")}
        {field("locality", "Lieu-dit, hameau", "Facultatif")}
        {field("city", "Commune")}
        {field("county", "Département")}
        {field("state", "Région")}
        {field("country", "Pays")}
      </div>
      <div className="field-group coords-group">
        <label className="field">
          <span>Latitude (° décimaux, N positif)</span>
          <input value={lat} onChange={(e) => setLat(e.target.value)} inputMode="decimal" placeholder="45.757814" />
        </label>
        <label className="field">
          <span>Longitude (° décimaux, E positif)</span>
          <input value={lon} onChange={(e) => setLon(e.target.value)} inputMode="decimal" placeholder="4.832011" />
        </label>
      </div>
      <div className="field-group">
        <label className="field">
          <span>Notes</span>
          <textarea value={input.notes ?? ""} onChange={(e) => set({ notes: e.target.value })} rows={2} />
        </label>
      </div>
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      <div className="editor-actions">
        <span className="spacer" />
        <button type="button" className="button button-plain" onClick={onCancel} disabled={pending}>
          Annuler
        </button>
        <button type="submit" className="button button-primary" disabled={pending || !input.name.trim()}>
          Enregistrer
        </button>
      </div>
    </form>
  );
}

function MergePanel({ place }: { place: Place }) {
  const [target, setTarget] = useState<PlaceChoice>({ place: null, text: "" });
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const merge = async () => {
    if (!target.place) return;
    setPending(true);
    setError(null);
    try {
      const kept = await mergePlaces(place.id, target.place.id);
      navigate(placeHref(kept.id));
    } catch (err) {
      setError(err instanceof Error ? err.message : "Fusion impossible");
      setPending(false);
    }
  };
  return (
    <section className="panel merge-panel">
      <h2>Fusionner un doublon</h2>
      <p className="panel-subtitle">
        Si « {place.name} » désigne le même endroit qu'un autre lieu, ses événements y seront rattachés et
        cette fiche supprimée.
      </p>
      <PlacePicker value={target} onChange={setTarget} excludeId={place.id} allowNew={false} placeholder="Lieu à conserver" />
      {error && <p className="form-error">{error}</p>}
      <div className="editor-actions">
        <span className="spacer" />
        <button type="button" className="button button-plain danger" disabled={!target.place || pending} onClick={() => void merge()}>
          Fusionner dans {target.place?.name ?? "…"}
        </button>
      </div>
    </section>
  );
}

export default function PlacePage({ id }: { id: string }) {
  const { session } = useSession();
  const [data, setData] = useState<{ place: PlaceDetails | null; geocoderEnabled: boolean } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [reload, setReload] = useState(0);

  useEffect(() => {
    let cancelled = false;
    setError(null);
    getPlace(id)
      .then((d) => !cancelled && setData(d))
      .catch((err) => !cancelled && setError(err instanceof Error ? err.message : "Erreur"));
    return () => {
      cancelled = true;
    };
  }, [id, reload]);

  const details = data?.place;
  const point = useMemo(
    () =>
      details?.place.latitude != null && details.place.longitude != null
        ? [{ id: details.place.id, latitude: details.place.latitude, longitude: details.place.longitude, label: details.place.name }]
        : [],
    [details],
  );

  if (error) return <div className="empty"><h2>Lieu indisponible</h2><p>{error}</p></div>;
  if (!data) return <p className="panel-subtitle">Chargement…</p>;
  if (!details) {
    return (
      <div className="empty">
        <h2>Lieu introuvable</h2>
        <p>Ce lieu n'existe pas, ou aucun de ses événements n'est public.</p>
        <a className="button button-tinted" href="#/lieux">Index des lieux</a>
      </div>
    );
  }
  const { place } = details;
  const sub = placeDetails(place);

  return (
    <article className="place">
      <p className="breadcrumb">
        <a href="#/lieux">Lieux</a> › {place.name}
      </p>
      <header className="profile-card">
        <span className="place-badge" aria-hidden>
          <PinIcon width={40} height={40} />
        </span>
        <div className="profile-text">
          <h1>{place.name}</h1>
          {sub && <p className="profile-life">{sub}</p>}
          <p className="profile-meta">
            {place.latitude != null && place.longitude != null ? (
              <>
                <span className="coords">{formatCoordinates(place.latitude, place.longitude)}</span>
                <span className="badge badge-muted">
                  {place.coordinatesSource === "NOMINATIM" ? "OpenStreetMap" : "Saisie manuelle"}
                </span>
                {place.mapUrl && (
                  <a href={place.mapUrl} target="_blank" rel="noreferrer">
                    Voir sur OpenStreetMap ↗
                  </a>
                )}
              </>
            ) : (
              <span>Coordonnées non renseignées</span>
            )}
          </p>
          {place.notes && <p className="profile-notes">{place.notes}</p>}
        </div>
        {session.canWrite && !editing && (
          <button type="button" className="button button-tinted button-small" onClick={() => setEditing(true)}>
            Modifier
          </button>
        )}
      </header>

      {editing && (
        <section className="panel place-editor">
          <PlaceEditor
            place={place}
            geocoderEnabled={data.geocoderEnabled}
            onCancel={() => setEditing(false)}
            onSaved={() => {
              setEditing(false);
              setReload((n) => n + 1);
            }}
          />
        </section>
      )}

      <div className="place-grid">
        {point.length > 0 && (
          <section className="panel map-panel">
            <MapView points={point} height={300} singleZoom={12} label={`Carte : ${place.name}`} />
          </section>
        )}
        <section className="stats">
          {[
            ["Naissances", details.births],
            ["Mariages", details.marriages],
            ["Décès", details.deaths],
          ].map(([label, n]) => (
            <div className="stat-tile" key={label}>
              <span className="stat-number">{n}</span>
              <span className="stat-label">{label}</span>
            </div>
          ))}
        </section>
      </div>

      <section className="results">
        <h2 className="list-heading">Chronologie des événements</h2>
        {details.events.length === 0 ? (
          <p className="list-empty">Aucun événement visible.</p>
        ) : (
          <ul className="list">
            {details.events.map((e, i) => (
              <li key={i} className="row place-event">
                <span className={`event-kind kind-${e.kind.toLowerCase()}`}>{KIND_LABEL[e.kind]}</span>
                <span className="event-when">{e.date?.display ?? "Date inconnue"}</span>
                <span className="event-who">
                  {e.persons.map((p, j) => (
                    <span key={p.id}>
                      {j > 0 && " et "}
                      <a href={personHref(p.id)}>{fullName(p)}</a>
                      {lifespan(p) && <span className="row-detail"> ({lifespan(p)})</span>}
                    </span>
                  ))}
                </span>
              </li>
            ))}
          </ul>
        )}
        {details.events.length < details.total && (
          <p className="panel-subtitle">
            {details.events.length} premiers événements affichés sur {details.total}.
          </p>
        )}
      </section>

      {session.canWrite && <MergePanel place={place} />}
    </article>
  );
}
