import { useEffect, useState } from "react";
import { fullName, searchPersons } from "../lib/api";
import { splitQuery } from "../lib/router";
import type { PersonSummary } from "../types/graphql";
import Avatar from "./Avatar";
import { CloseIcon, SearchIcon } from "./Icons";

interface PersonPickerProps {
  value: PersonSummary | null;
  onChange: (person: PersonSummary | null) => void;
  excludeId?: string;
  placeholder?: string;
}

/** Choix d'une personne par son nom, avec suggestions au fil de la frappe. */
export default function PersonPicker({ value, onChange, excludeId, placeholder }: PersonPickerProps) {
  const [text, setText] = useState("");
  const [suggestions, setSuggestions] = useState<PersonSummary[]>([]);
  const [open, setOpen] = useState(false);

  useEffect(() => {
    const { surname, firstName } = splitQuery(text);
    if (surname.length < 2) {
      setSuggestions([]);
      return;
    }
    let cancelled = false;
    const timer = window.setTimeout(() => {
      searchPersons(surname, firstName)
        .then((found) => {
          if (!cancelled) setSuggestions(found.filter((p) => p.id !== excludeId).slice(0, 8));
        })
        .catch(() => !cancelled && setSuggestions([]));
    }, 200);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [text, excludeId]);

  if (value) {
    return (
      <div className="picker-chip">
        <Avatar firstName={value.firstName} surname={value.surname} sex={value.sex} size="sm" />
        <span>{fullName(value)}</span>
        <button
          type="button"
          className="icon-button"
          aria-label="Changer de personne"
          onClick={() => onChange(null)}
        >
          <CloseIcon width={16} height={16} />
        </button>
      </div>
    );
  }

  return (
    <div className="picker">
      <div className="input-with-icon">
        <SearchIcon width={16} height={16} />
        <input
          value={text}
          onChange={(e) => {
            setText(e.target.value);
            setOpen(true);
          }}
          onFocus={() => setOpen(true)}
          onBlur={() => window.setTimeout(() => setOpen(false), 150)}
          placeholder={placeholder ?? "Nom, prénom"}
          aria-label="Rechercher une personne"
          aria-autocomplete="list"
        />
      </div>
      {open && suggestions.length > 0 && (
        <ul className="picker-list" role="listbox">
          {suggestions.map((person) => (
            <li key={person.id} role="option" aria-selected={false}>
              <button
                type="button"
                onMouseDown={(e) => e.preventDefault()}
                onClick={() => {
                  onChange(person);
                  setText("");
                  setOpen(false);
                }}
              >
                <Avatar firstName={person.firstName} surname={person.surname} sex={person.sex} size="sm" />
                <span>{fullName(person)}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
