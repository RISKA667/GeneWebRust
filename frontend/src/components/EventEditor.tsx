import { useState } from "react";
import type { EventDetails, EventInput, SourceInput } from "../types/graphql";
import { CloseIcon } from "./Icons";
import PlacePicker, { type PlaceChoice } from "./PlacePicker";

interface EventEditorProps {
  title: string;
  initial: EventDetails | null;
  onSave: (input: EventInput) => Promise<void>;
  onDelete?: () => Promise<void>;
  onCancel: () => void;
}

const EMPTY_SOURCE: SourceInput = { title: "", publicationInfo: "", repository: "" };

/** Formulaire d'un événement : date en texte libre, lieu, notes, sources. */
export default function EventEditor({ title, initial, onSave, onDelete, onCancel }: EventEditorProps) {
  const [date, setDate] = useState(initial?.date?.display ?? "");
  const [place, setPlace] = useState<PlaceChoice>({
    place: initial?.place ?? null,
    text: initial?.place?.name ?? "",
  });
  const [notes, setNotes] = useState(initial?.notes ?? "");
  const [sources, setSources] = useState<SourceInput[]>(
    initial?.sources.map((s) => ({
      title: s.title,
      author: s.author,
      publicationInfo: s.publicationInfo ?? "",
      repository: s.repository ?? "",
      notes: s.notes,
    })) ?? [],
  );
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const run = async (action: () => Promise<void>) => {
    setPending(true);
    setError(null);
    try {
      await action();
    } catch (err) {
      setError(err instanceof Error ? err.message : "Enregistrement impossible");
      setPending(false);
    }
  };

  const updateSource = (index: number, patch: Partial<SourceInput>) =>
    setSources((list) => list.map((s, i) => (i === index ? { ...s, ...patch } : s)));

  return (
    <form
      className="editor"
      onSubmit={(e) => {
        e.preventDefault();
        void run(() =>
          onSave({ date, placeId: place.place?.id ?? null, place: place.text, notes, sources }),
        );
      }}
    >
      <h3>{title}</h3>
      <div className="field-group">
        <label className="field">
          <span>Date</span>
          <input
            value={date}
            onChange={(e) => setDate(e.target.value)}
            placeholder="12/03/1850, mars 1850, vers 1850, avant 1900…"
            autoComplete="off"
          />
        </label>
        <div className="field">
          <span>Lieu</span>
          <PlacePicker value={place} onChange={setPlace} />
        </div>
        <label className="field">
          <span>Notes</span>
          <textarea value={notes} onChange={(e) => setNotes(e.target.value)} rows={2} />
        </label>
      </div>
      <p className="editor-hint">
        Date : jour, mois ou année seuls acceptés ; « vers », « avant », « après » et « entre … et … »
        pour une date incertaine.
      </p>

      <div className="editor-sources">
        <h4>Sources</h4>
        {sources.map((source, index) => (
          <div className="field-group source-group" key={index}>
            <button
              type="button"
              className="icon-button source-remove"
              aria-label={`Retirer la source ${index + 1}`}
              onClick={() => setSources((list) => list.filter((_, i) => i !== index))}
            >
              <CloseIcon width={14} height={14} />
            </button>
            <label className="field">
              <span>Titre</span>
              <input
                value={source.title}
                onChange={(e) => updateSource(index, { title: e.target.value })}
                placeholder="Acte de naissance, registre paroissial…"
                required
              />
            </label>
            <label className="field">
              <span>Référence</span>
              <input
                value={source.publicationInfo ?? ""}
                onChange={(e) => updateSource(index, { publicationInfo: e.target.value })}
                placeholder="Cote, folio, numéro d'acte…"
              />
            </label>
            <label className="field">
              <span>Dépôt</span>
              <input
                value={source.repository ?? ""}
                onChange={(e) => updateSource(index, { repository: e.target.value })}
                placeholder="Archives départementales, mairie…"
              />
            </label>
          </div>
        ))}
        <button
          type="button"
          className="button button-tinted button-small"
          onClick={() => setSources((list) => [...list, { ...EMPTY_SOURCE }])}
        >
          Ajouter une source
        </button>
      </div>

      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      <div className="editor-actions">
        {onDelete && (
          <button
            type="button"
            className="button button-plain danger"
            disabled={pending}
            onClick={() => void run(onDelete)}
          >
            Supprimer
          </button>
        )}
        <span className="spacer" />
        <button type="button" className="button button-plain" onClick={onCancel} disabled={pending}>
          Annuler
        </button>
        <button type="submit" className="button button-primary" disabled={pending}>
          {pending ? "Enregistrement…" : "Enregistrer"}
        </button>
      </div>
    </form>
  );
}
