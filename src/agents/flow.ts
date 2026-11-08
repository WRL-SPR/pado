// Flows (engine 4): a task's browser actions, as the verification gate's relay saw them, turned into
// a draft Playwright script and the SKILL.md that says when to use it and what it needs. Values
// typed into secret fields were never recorded; they become inputs the flow asks for.
type Target = { role?: string; name?: string; element?: string };
export type Step = {
  tool: string;
  url?: string;
  to?: string | Target;
  target?: Target;
  from?: Target;
  text?: string | null;
  secret?: boolean;
  submit?: boolean;
  values?: string[];
  fields?: (Target & { field?: string; value?: string | null; secret?: boolean })[];
  key?: string;
  accept?: boolean;
};

const js = (s: string) => JSON.stringify(s);
/** An input's name from a field's label: letters, digits and _ only. */
const inputName = (label: string, taken: Set<string>) => {
  let base = label.toLowerCase().replace(/[^a-z0-9가-힣]+/g, "_").replace(/^_+|_+$/g, "") || "value";
  if (/^[0-9]/.test(base)) base = `v_${base}`;
  let name = base;
  for (let n = 2; taken.has(name); n++) name = `${base}_${n}`;
  taken.add(name);
  return name;
};

/** Playwright locator for a recorded element: by role and accessible name when known. */
function locate(t: Target | undefined) {
  if (t?.role && t.name) return `page.getByRole(${js(t.role)}, { name: ${js(t.name)} })`;
  if (t?.name) return `page.getByText(${js(t.name)})`;
  return `page.getByText(${js(t?.element || "?")}) /* 요소를 확인해 주세요 */`;
}

export interface Draft {
  skillMd: string;
  flowJs: string;
  inputs: { name: string; secret: boolean; example?: string }[];
}

/** A draft flow from recorded steps. The first page opened becomes the `url` input. */
export function draftFlow(name: string, description: string, steps: Step[]): Draft {
  const taken = new Set<string>(["url"]);
  const inputs: Draft["inputs"] = [];
  const lines: string[] = [];
  let firstUrl = "";
  const ask = (label: string, secret: boolean, example?: string) => {
    const n = inputName(label, taken);
    inputs.push({ name: n, secret, example: secret ? undefined : example ?? undefined });
    return n;
  };
  for (const s of steps) {
    switch (s.tool) {
      case "browser_navigate": {
        const to = typeof s.to === "string" ? s.to : "";
        if (!firstUrl) {
          firstUrl = to;
          lines.push(`await page.goto(input.url);`);
        } else lines.push(`await page.goto(${js(to)});`);
        break;
      }
      case "browser_click":
        lines.push(`await ${locate(s.target)}.click();`);
        break;
      case "browser_hover":
        lines.push(`await ${locate(s.target)}.hover();`);
        break;
      case "browser_type": {
        const label = s.target?.name || s.target?.element || "text";
        const n = ask(label, !!s.secret, s.text ?? undefined);
        lines.push(`await ${locate(s.target)}.fill(input.${n});`);
        if (s.submit) lines.push(`await page.keyboard.press("Enter");`);
        break;
      }
      case "browser_fill_form":
        for (const f of s.fields ?? []) {
          const n = ask(f.field || f.name || f.element || "field", !!f.secret, f.value ?? undefined);
          lines.push(`await ${locate(f)}.fill(input.${n});`);
        }
        break;
      case "browser_select_option":
        lines.push(`await ${locate(s.target)}.selectOption(${JSON.stringify(s.values ?? [])});`);
        break;
      case "browser_press_key":
        lines.push(`await page.keyboard.press(${js(s.key ?? "")});`);
        break;
      case "browser_drag":
        lines.push(`await ${locate(s.from)}.dragTo(${locate(typeof s.to === "object" ? s.to : undefined)});`);
        break;
      case "browser_handle_dialog":
        lines.push(`page.once("dialog", (d) => d.${s.accept ? "accept" : "dismiss"}());`);
        break;
      case "browser_file_upload":
      case "browser_drop":
        lines.push(`// 파일 올리기: 이 단계는 사용자가 고른 파일로 바꿔 주세요 (input.files).`);
        break;
      default:
        lines.push(`// ${s.tool}: 자동으로 옮기지 못한 단계예요. 확인해 주세요.`);
    }
  }
  const flowJs = `// Pado가 작업의 브라우저 동작으로 만든 초안이에요. 실행 전에 확인해 주세요.
// page: 작업의 브라우저 탭, input: SKILL.md의 입력값.
export default async function run(page, input) {
${lines.map((l) => `  ${l}`).join("\n")}
}
`;
  const inputLines = [
    `- \`url\`: 시작 주소${firstUrl ? ` (녹화할 때: ${firstUrl})` : ""}`,
    ...inputs.map((i) => `- \`${i.name}\`${i.secret ? ": 비밀값이에요. 녹화하지 않았으니 실행할 때 받아야 해요." : i.example ? ` (녹화할 때: ${i.example})` : ""}`),
  ];
  const skillMd = `---
name: ${name}
description: ${description.replace(/\r?\n/g, " ")}
pado-kind: flow
---

# ${name}

${description}

## 입력값

${inputLines.join("\n")}

## 쓰는 법

\`flow.js\`를 Pado 브라우저에서 실행해요. 단계마다 검증 관문이 위험한 동작(결제, 삭제, 비밀번호 입력 등)을 물어요.
녹화된 ${steps.length}단계로 만든 초안이라, 처음 쓰기 전에 각 단계의 요소가 맞는지 확인해 주세요.
`;
  return { skillMd, flowJs, inputs };
}

/** A flow's inputs, read back from the "## 입력값" list of its SKILL.md (as draftFlow writes it). */
export function flowInputs(skillMd: string): Draft["inputs"] {
  const section = skillMd.split(/^## 입력값\s*$/m)[1]?.split(/^## /m)[0] ?? "";
  return [...section.matchAll(/^- `([^`]+)`(.*)$/gm)].map(([, name, rest]) => ({
    name,
    secret: /비밀/.test(rest),
    example: /녹화할 때: (.*)\)\s*$/.exec(rest)?.[1],
  }));
}
