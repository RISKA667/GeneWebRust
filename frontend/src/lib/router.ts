import { useEffect, useState } from "react";

export type PersonTab = "evenements" | "arbre" | "famille" | "analyses";

export type Route =
  | { name: "home"; surname: string; firstName: string }
  | { name: "person"; id: string; tab: PersonTab };

const TABS: PersonTab[] = ["evenements", "arbre", "famille", "analyses"];

/** Lit une route dans un fragment d'URL (`#/personne/<id>/famille`…). */
export function parseRoute(hash: string): Route {
  const [path, queryString = ""] = hash.replace(/^#/, "").split("?");
  const parts = path.split("/").filter(Boolean).map(decodeURIComponent);
  if (parts[0] === "personne" && parts[1]) {
    const tab = TABS.includes(parts[2] as PersonTab) ? (parts[2] as PersonTab) : "evenements";
    return { name: "person", id: parts[1], tab };
  }
  const query = new URLSearchParams(queryString);
  return {
    name: "home",
    surname: query.get("nom") ?? "",
    firstName: query.get("prenom") ?? "",
  };
}

export function personHref(id: string, tab: PersonTab = "evenements") {
  return `#/personne/${encodeURIComponent(id)}/${tab}`;
}

export function searchHref(surname: string, firstName = "") {
  const query = new URLSearchParams();
  if (surname) query.set("nom", surname);
  if (firstName) query.set("prenom", firstName);
  const qs = query.toString();
  return qs ? `#/recherche?${qs}` : "#/";
}

export function navigate(href: string) {
  window.location.hash = href.replace(/^#/, "");
}

export function useRoute(): Route {
  const [route, setRoute] = useState(() => parseRoute(window.location.hash));
  useEffect(() => {
    const onChange = () => {
      setRoute(parseRoute(window.location.hash));
      window.scrollTo({ top: 0 });
    };
    window.addEventListener("hashchange", onChange);
    return () => window.removeEventListener("hashchange", onChange);
  }, []);
  return route;
}

/**
 * Découpe une saisie libre « Nom Prénom » : le premier mot est le nom,
 * le reste le prénom.
 */
export function splitQuery(text: string): { surname: string; firstName: string } {
  const [surname = "", ...rest] = text.trim().split(/\s+/);
  return { surname, firstName: rest.join(" ") };
}
