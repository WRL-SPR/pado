// The Pado mark: two ink waves forming a P, plus the vermilion seal. Source of truth is brand/.
export const HEAD =
  "M22 7H40.5C51 7 58.5 13.6 58.5 22.3 58.5 28.6 54.6 33.1 49 34.4 50.2 30.6 48.5 26.8 44 24.9 36.2 21.7 25.6 23.7 13.5 31.6L20.3 9.6C20.6 8.2 21 7 22 7Z";
export const BODY =
  "M3.5 59C14 45.5 26 35 39.5 31.2 45.4 29.6 50.3 32.8 49.8 38 49.4 42.4 45.7 44.9 42.4 43.9 39.7 43 38.6 40.3 39.6 38.2 35.5 40.4 31.8 44.3 28.2 48.7 23.6 54.3 18.6 58.3 11.5 58.8Z";

/** Below ~24px the seal is drawn larger so it does not disappear. */
export function PadoMark({ size = 20 }: { size?: number }) {
  const small = size <= 24;
  return (
    <svg width={size} height={size} viewBox="0 0 64 64" role="img" aria-label="Pado">
      <path d={HEAD} fill="currentColor" />
      <path d={BODY} fill="currentColor" />
      {small ? (
        <rect x="49" y="46" width="12" height="12" rx="2" fill="var(--seal)" />
      ) : (
        <rect x="52.5" y="50" width="6" height="8.5" rx="1.2" fill="var(--seal)" />
      )}
    </svg>
  );
}
