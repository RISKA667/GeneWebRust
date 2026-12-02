import type { ReactNode } from "react";

interface Segment<T extends string | number> {
  value: T;
  label: ReactNode;
  href?: string;
}

interface SegmentedControlProps<T extends string | number> {
  segments: Segment<T>[];
  value: T;
  onChange?: (value: T) => void;
  label: string;
  size?: "md" | "sm";
}

/** Contrôle segmenté ; chaque segment peut être un lien (onglets d'URL). */
export default function SegmentedControl<T extends string | number>({
  segments,
  value,
  onChange,
  label,
  size = "md",
}: SegmentedControlProps<T>) {
  return (
    <div className={`segmented segmented-${size}`} role="tablist" aria-label={label}>
      {segments.map((segment) => {
        const selected = segment.value === value;
        const className = selected ? "segment selected" : "segment";
        return segment.href ? (
          <a
            key={segment.value}
            href={segment.href}
            role="tab"
            aria-selected={selected}
            className={className}
          >
            {segment.label}
          </a>
        ) : (
          <button
            key={segment.value}
            type="button"
            role="tab"
            aria-selected={selected}
            className={className}
            onClick={() => onChange?.(segment.value)}
          >
            {segment.label}
          </button>
        );
      })}
    </div>
  );
}
