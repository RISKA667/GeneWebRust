/** Session du wizard, telle que renvoyée par `/api/auth/me` et `/api/auth/login`. */
export interface Session {
  authenticated: boolean;
  id?: string;
  username?: string;
  isAdmin: boolean;
  canWrite: boolean;
  canReadPrivate: boolean;
}

export const ANONYMOUS: Session = {
  authenticated: false,
  isAdmin: false,
  canWrite: false,
  canReadPrivate: false,
};

const AUTH_BASE = import.meta.env.VITE_AUTH_URL ?? "/api/auth";

async function readError(response: Response): Promise<string> {
  if (response.status === 429) {
    const retry = response.headers.get("Retry-After");
    const minutes = retry ? Math.ceil(Number(retry) / 60) : null;
    return minutes
      ? `Trop de tentatives, réessaie dans ${minutes} min.`
      : "Trop de tentatives, réessaie plus tard.";
  }
  try {
    const body = (await response.json()) as { error?: string };
    if (body.error) return body.error;
  } catch {
    // corps non JSON
  }
  return `Erreur ${response.status}`;
}

export async function fetchSession(): Promise<Session> {
  const response = await fetch(`${AUTH_BASE}/me`, { credentials: "include" });
  if (!response.ok) {
    throw new Error(await readError(response));
  }
  return (await response.json()) as Session;
}

export async function login(username: string, password: string): Promise<Session> {
  const response = await fetch(`${AUTH_BASE}/login`, {
    method: "POST",
    credentials: "include",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ username, password }),
  });
  if (!response.ok) {
    throw new Error(await readError(response));
  }
  return (await response.json()) as Session;
}

export async function logout(): Promise<void> {
  const response = await fetch(`${AUTH_BASE}/logout`, {
    method: "POST",
    credentials: "include",
  });
  if (!response.ok) {
    throw new Error(await readError(response));
  }
}
