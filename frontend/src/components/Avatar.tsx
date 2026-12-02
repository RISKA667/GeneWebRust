import type { Sex } from "../types/graphql";

interface AvatarProps {
  firstName: string;
  surname: string;
  sex: Sex;
  size?: "sm" | "md" | "lg" | "xl";
}

/** Pastille aux initiales, teintée selon le sexe. */
export default function Avatar({ firstName, surname, sex, size = "md" }: AvatarProps) {
  const initials = `${firstName.trim().charAt(0)}${surname.trim().charAt(0)}`.toUpperCase();
  return (
    <span className={`avatar avatar-${size} sex-${sex.toLowerCase()}`} aria-hidden>
      {initials || "?"}
    </span>
  );
}
