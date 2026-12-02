import { useEffect, useRef } from "react";
import L from "leaflet";
import "leaflet/dist/leaflet.css";

export interface MapPoint {
  id: string;
  latitude: number;
  longitude: number;
  label: string;
  href?: string;
  /** Rayon du repère (proportionnel à l'importance du lieu). */
  weight?: number;
}

interface MapViewProps {
  points: MapPoint[];
  height?: number;
  /** Zoom quand un seul point est affiché. */
  singleZoom?: number;
  label: string;
}

/**
 * Carte OpenStreetMap (Leaflet). Les repères sont des cercles vectoriels :
 * pas d'image à charger, net à tous les zooms.
 */
export default function MapView({ points, height = 320, singleZoom = 12, label }: MapViewProps) {
  const container = useRef<HTMLDivElement>(null);
  const map = useRef<L.Map | null>(null);
  const layer = useRef<L.LayerGroup | null>(null);

  useEffect(() => {
    if (!container.current || map.current) return;
    map.current = L.map(container.current, { scrollWheelZoom: false, attributionControl: true });
    L.tileLayer("https://tile.openstreetmap.org/{z}/{x}/{y}.png", {
      maxZoom: 19,
      attribution:
        '&copy; <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noreferrer">OpenStreetMap</a>',
    }).addTo(map.current);
    layer.current = L.layerGroup().addTo(map.current);
    return () => {
      map.current?.remove();
      map.current = null;
    };
  }, []);

  useEffect(() => {
    const m = map.current;
    const group = layer.current;
    if (!m || !group) return;
    group.clearLayers();
    const accent = getComputedStyle(document.documentElement).getPropertyValue("--accent").trim() || "#0071e3";
    for (const point of points) {
      const marker = L.circleMarker([point.latitude, point.longitude], {
        radius: Math.min(16, 6 + 2 * Math.sqrt(point.weight ?? 1)),
        color: "#fff",
        weight: 2,
        fillColor: accent,
        fillOpacity: 0.9,
      })
        .bindTooltip(point.label, { direction: "top", offset: [0, -6] })
        .addTo(group);
      if (point.href) {
        const href = point.href;
        marker.on("click", () => {
          window.location.hash = href.replace(/^#/, "");
        });
      }
    }
    if (points.length === 1) {
      m.setView([points[0].latitude, points[0].longitude], singleZoom);
    } else if (points.length > 1) {
      m.fitBounds(
        L.latLngBounds(points.map((p) => [p.latitude, p.longitude] as [number, number])),
        { padding: [36, 36], maxZoom: 13 },
      );
    } else {
      m.setView([46.6, 2.4], 5);
    }
  }, [points, singleZoom]);

  return <div ref={container} className="map" style={{ height }} role="region" aria-label={label} />;
}
