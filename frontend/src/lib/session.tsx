import { createContext, useContext } from "react";
import { ANONYMOUS, type Session } from "./auth";

export interface SessionContextValue {
  session: Session;
  /** Incrémenté à chaque connexion/déconnexion, pour recharger les données. */
  version: number;
  openLogin: () => void;
  signOut: () => Promise<void>;
}

export const SessionContext = createContext<SessionContextValue>({
  session: ANONYMOUS,
  version: 0,
  openLogin: () => {},
  signOut: async () => {},
});

export function useSession() {
  return useContext(SessionContext);
}
