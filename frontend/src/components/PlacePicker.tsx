import { useEffect, useState } from "react";
import { countsLabel, getPlaces, placeDetails } from "../lib/api";
import type { Place, PlaceSummary } from "../types/graphql";
import { CloseIcon, PinIcon } from "./Icons";

export interface PlaceChoice {
  /** Lieu existant choisi dans la liste. */
  place: (PlaceSummary & Partial<Place>) | null;
  /** Texte saisi (nouveau lieu ou recherche). */
  text: string;
}

interface PlacePickerProps {
  value: PlaceChoice;
  onChange: (value: PlaceChoice) => void;
  excludeId?: string;
  allowNew?: boolean;
  placeholder?: string;
}

/**
 * Choix d'un lieu par son nom. Un lieu choisi dans la liste est désigné par
 * son identifiant : deux communes homonymes ne sont jamais confondues.
 */
export default function PlacePicker({
  value,
  onChange,
  excludeId,
  allowNew = true,
  placeholder = "Commune, département, pays",
}: PlacePickerProps) {
  const [suggestions, setSuggestions] = useState<{ place: Place; total: number; births: number; marriages: number; deaths: number }[]>([]);
  const [open, setOpen] = useState(false);

  useEffect(() => {
    const text = value.text.trim();
    if (value.place || text.length < 2) {
      setSuggestions([]);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(() => {
      getPlaces(text, 8)
        .then((page) => !cancelled && setSuggestions(page.entries.filter((e) => e.place.id !== excludeId)))
        .catch(() => !cancelled && setSuggestions([]));
    }, 200);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [value.text, value.place, excludeId]);

  if (value.place) {
    const details = value.place.city !== undefined ? placeDetails(value.place as Place) : "";
    return (
      <div className="picker-chip place-chip">
        <PinIcon width={18} height={18} />
        <span>
          {value.place.name}
          {details && <span className="row-detail"> · {details}</span>}
        </span>
        <button
          type="button"
          className="icon-button"
          aria-label="Changer de lieu"
          onClick={() => onChange({ place: null, text: "" })}
        >
          <CloseIcon width={16} height={16} />
        </button>
      </div>
    );
  }

  const exact = suggestions.filter((s) => s.place.name.toLowerCase() === value.text.trim().toLowerCase());
  return (
    <div className="picker place-picker">
      <input
        value={value.text}
        onChange={(e) => {
          onChange({ place: null, text: e.target.value });
          setOpen(true);
        }}
        onFocus={() => setOpen(true)}
        onBlur={() => window.setTimeout(() => setOpen(false), 150)}
        placeholder={placeholder}
        aria-label="Lieu"
        aria-autocomplete="list"
        autoComplete="off"
      />
      {open && suggestions.length > 0 && (
        <ul className="picker-list" role="listbox">
          {suggestions.map(({ place, ...counts }) => (
            <li key={place.id} role="option" aria-selected={false}>
              <button
                type="button"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  onChange({ place, text: place.name });
                  setOpen(false);
                }}
              >
                <PinIcon width={18} height={18} className={place.latitude == null ? "pin-muted" : "pin"} />
                <span className="row-text">
                  <span className="row-title">{place.name}</span>
                  <span className="row-detail">
                    {[placeDetails(place), countsLabel(counts)].filter(Boolean).join(" · ")}
                  </span>
                </span>
              </button>
            </li>
          ))}
        </ul>
      )}
      {value.text.trim() && (
        <p className="picker-hint">
          {exact.length > 1
            ? "Plusieurs lieux portent ce nom : choisissez le bon dans la liste."
            : exact.length === 1
              ? "Lieu existant : choisissez-le dans la liste pour le désigner sans ambiguïté."
              : !allowNew
                ? ""
                : suggestions.length > 0
                  ? `Choisissez un lieu existant, ou poursuivez la saisie pour créer « ${value.text.trim()} ».`
                  : `Nouveau lieu « ${value.text.trim()} » : il sera créé à l'enregistrement.`}
        </p>
      )}
    </div>
  );
}
