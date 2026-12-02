import { useState } from "react";
import { login, logout, type Session } from "../lib/auth";

interface LoginPanelProps {
  session: Session;
  onSessionChange: (session: Session | null) => void;
}

export default function LoginPanel({ session, onSessionChange }: LoginPanelProps) {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleLogin = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    setPending(true);
    setError(null);
    try {
      const next = await login(username.trim(), password);
      setPassword("");
      onSessionChange(next);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Connexion impossible");
    } finally {
      setPending(false);
    }
  };

  const handleLogout = async () => {
    setPending(true);
    setError(null);
    try {
      await logout();
      onSessionChange(null);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Déconnexion impossible");
    } finally {
      setPending(false);
    }
  };

  if (session.authenticated) {
    return (
      <div className="login-panel">
        <p>
          Connecté : <strong>{session.username}</strong>
          <span className="tag role">
            {session.isAdmin
              ? "Administrateur"
              : session.canWrite
                ? "Rédacteur"
                : session.canReadPrivate
                  ? "Lecture seule"
                  : "Sans droits"}
          </span>
        </p>
        <button onClick={() => void handleLogout()} disabled={pending}>
          Se déconnecter
        </button>
        {error && <p className="error">{error}</p>}
      </div>
    );
  }

  return (
    <form className="login-panel" onSubmit={handleLogin}>
      <p className="muted">Wizards : connecte-toi pour voir et modifier les fiches privées.</p>
      <div className="login-fields">
        <label>
          Identifiant
          <input
            type="text"
            value={username}
            onChange={(event) => setUsername(event.target.value)}
            autoComplete="username"
            required
          />
        </label>
        <label>
          Mot de passe
          <input
            type="password"
            value={password}
            onChange={(event) => setPassword(event.target.value)}
            autoComplete="current-password"
            required
          />
        </label>
        <button type="submit" disabled={pending || !username.trim() || !password}>
          {pending ? "Connexion…" : "Se connecter"}
        </button>
      </div>
      {error && <p className="error">{error}</p>}
    </form>
  );
}
