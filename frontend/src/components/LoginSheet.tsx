import { useEffect, useRef, useState } from "react";
import { login, type Session } from "../lib/auth";
import { CloseIcon } from "./Icons";

interface LoginSheetProps {
  onClose: () => void;
  onSignedIn: (session: Session) => void;
}

/** Fenêtre de connexion des wizards, centrée sur un fond flouté. */
export default function LoginSheet({ onClose, onSignedIn }: LoginSheetProps) {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const firstField = useRef<HTMLInputElement>(null);

  useEffect(() => {
    firstField.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const submit = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setPending(true);
    setError(null);
    try {
      onSignedIn(await login(username.trim(), password));
    } catch (err) {
      setError(err instanceof Error ? err.message : "Connexion impossible");
      setPending(false);
    }
  };

  return (
    <div className="sheet-backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <form
        className="sheet"
        role="dialog"
        aria-modal="true"
        aria-labelledby="login-title"
        onSubmit={submit}
      >
        <button type="button" className="icon-button sheet-close" onClick={onClose} aria-label="Fermer">
          <CloseIcon width={18} height={18} />
        </button>
        <h2 id="login-title">Connexion</h2>
        <p className="sheet-subtitle">
          Réservée aux wizards : consultez les fiches privées et modifiez la base.
        </p>
        <div className="field-group">
          <label className="field">
            <span>Identifiant</span>
            <input
              ref={firstField}
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              autoComplete="username"
              autoCapitalize="none"
              spellCheck={false}
              required
            />
          </label>
          <label className="field">
            <span>Mot de passe</span>
            <input
              type="password"
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              autoComplete="current-password"
              required
            />
          </label>
        </div>
        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}
        <button
          type="submit"
          className="button button-primary button-block"
          disabled={pending || !username.trim() || !password}
        >
          {pending ? "Connexion…" : "Se connecter"}
        </button>
      </form>
    </div>
  );
}
