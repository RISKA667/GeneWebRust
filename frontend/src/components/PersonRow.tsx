import { fullName, lifespan } from "../lib/api";
import { personHref } from "../lib/router";
import type { PersonSummary } from "../types/graphql";
import Avatar from "./Avatar";
import { ChevronRight, LockIcon } from "./Icons";

interface PersonRowProps {
  person: PersonSummary;
  detail?: string;
}

/** Ligne de liste groupée menant à la fiche d'une personne. */
export default function PersonRow({ person, detail }: PersonRowProps) {
  const subtitle = [detail, lifespan(person), person.birth?.place?.name].filter(Boolean).join(" · ");
  return (
    <li>
      <a className="row" href={personHref(person.id)}>
        <Avatar firstName={person.firstName} surname={person.surname} sex={person.sex} size="sm" />
        <span className="row-text">
          <span className="row-title">{fullName(person)}</span>
          {subtitle && <span className="row-detail">{subtitle}</span>}
        </span>
        {!person.public && (
          <span className="badge badge-private" title="Fiche privée">
            <LockIcon width={13} height={13} /> Privée
          </span>
        )}
        <ChevronRight className="row-chevron" width={18} height={18} />
      </a>
    </li>
  );
}
