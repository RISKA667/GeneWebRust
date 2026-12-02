import type { SVGProps } from "react";

type IconProps = SVGProps<SVGSVGElement>;

function base(props: IconProps) {
  return {
    width: 20,
    height: 20,
    viewBox: "0 0 24 24",
    fill: "none",
    stroke: "currentColor",
    strokeWidth: 1.8,
    strokeLinecap: "round" as const,
    strokeLinejoin: "round" as const,
    "aria-hidden": true,
    ...props,
  };
}

export const SearchIcon = (p: IconProps) => (
  <svg {...base(p)}>
    <circle cx="11" cy="11" r="6.5" />
    <path d="m20 20-4.2-4.2" />
  </svg>
);

export const ChevronRight = (p: IconProps) => (
  <svg {...base(p)}>
    <path d="m9 6 6 6-6 6" />
  </svg>
);

export const ChevronLeft = (p: IconProps) => (
  <svg {...base(p)}>
    <path d="m15 6-6 6 6 6" />
  </svg>
);

export const LockIcon = (p: IconProps) => (
  <svg {...base(p)}>
    <rect x="5" y="11" width="14" height="9" rx="2.5" />
    <path d="M8 11V8a4 4 0 0 1 8 0v3" />
  </svg>
);

export const TreeIcon = (p: IconProps) => (
  <svg {...base(p)}>
    <rect x="3" y="9.5" width="6" height="5" rx="1.5" />
    <rect x="15" y="3.5" width="6" height="5" rx="1.5" />
    <rect x="15" y="15.5" width="6" height="5" rx="1.5" />
    <path d="M9 12h3m0-6v12m0-12h3m-3 12h3" />
  </svg>
);

export const PeopleIcon = (p: IconProps) => (
  <svg {...base(p)}>
    <circle cx="9" cy="8" r="3.2" />
    <path d="M3.5 19c.6-3.2 2.8-5 5.5-5s4.9 1.8 5.5 5" />
    <circle cx="17" cy="9" r="2.4" />
    <path d="M16 14.2c2.3.1 3.9 1.6 4.5 4.3" />
  </svg>
);

export const ChartIcon = (p: IconProps) => (
  <svg {...base(p)}>
    <path d="M4 20V10m6 10V4m6 16v-7m4 7H3" />
  </svg>
);

export const CalendarIcon = (p: IconProps) => (
  <svg {...base(p)}>
    <rect x="3.5" y="5" width="17" height="15" rx="3" />
    <path d="M3.5 10h17M8 3v4m8-4v4" />
  </svg>
);

export const PinIcon = (p: IconProps) => (
  <svg {...base(p)}>
    <path d="M12 21s-6.5-5.6-6.5-11a6.5 6.5 0 0 1 13 0c0 5.4-6.5 11-6.5 11Z" />
    <circle cx="12" cy="10" r="2.4" />
  </svg>
);

export const CloseIcon = (p: IconProps) => (
  <svg {...base(p)}>
    <path d="m6 6 12 12M18 6 6 18" />
  </svg>
);

/** Emblème de Roglo : un petit arbre généalogique stylisé. */
export const BrandMark = (p: IconProps) => (
  <svg width={28} height={28} viewBox="0 0 28 28" aria-hidden {...p}>
    <defs>
      <linearGradient id="roglo-mark" x1="0" y1="0" x2="1" y2="1">
        <stop offset="0" stopColor="#34c759" />
        <stop offset="1" stopColor="#0a84ff" />
      </linearGradient>
    </defs>
    <rect width="28" height="28" rx="7.5" fill="url(#roglo-mark)" />
    <g fill="none" stroke="#fff" strokeWidth="1.9" strokeLinecap="round">
      <path d="M14 21v-6m0 0-5-4m5 4 5-4" />
    </g>
    <g fill="#fff">
      <circle cx="14" cy="21.5" r="2.4" />
      <circle cx="8.5" cy="10.5" r="2.4" />
      <circle cx="19.5" cy="10.5" r="2.4" />
    </g>
  </svg>
);
