// Small text badges per file type. Color here marks the language, like syntax colors do;
// the UI chrome itself stays ink and ivory.
const TYPES: Record<string, [string, string]> = {
  ts: ["TS", "#5B9BEA"],
  tsx: ["TS", "#5B9BEA"],
  mts: ["TS", "#5B9BEA"],
  js: ["JS", "#D8B94A"],
  jsx: ["JS", "#D8B94A"],
  mjs: ["JS", "#D8B94A"],
  cjs: ["JS", "#D8B94A"],
  py: ["PY", "#6FA8DC"],
  cs: ["C#", "#A88BE0"],
  c: ["C", "#8EA6C8"],
  h: ["H", "#8EA6C8"],
  cpp: ["C++", "#8EA6C8"],
  cc: ["C++", "#8EA6C8"],
  hpp: ["H++", "#8EA6C8"],
  rs: ["RS", "#D98B62"],
  json: ["{}", "#D8B94A"],
  md: ["MD", "#A3A3A3"],
  html: ["<>", "#E07B5A"],
  css: ["#", "#6FA8DC"],
  scss: ["#", "#D17BA6"],
  yml: ["YML", "#B48BD9"],
  yaml: ["YML", "#B48BD9"],
  toml: ["TML", "#A3A3A3"],
  sh: [">_", "#8FBF7F"],
  ps1: [">_", "#6FA8DC"],
  sql: ["SQL", "#D8B94A"],
};

export function FileIcon({ name }: { name: string }) {
  const ext = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
  const [label, color] = TYPES[ext] ?? ["", "#737373"];
  return (
    <span className="file-icon" style={{ color }} aria-hidden="true">
      {label || "•"}
    </span>
  );
}
