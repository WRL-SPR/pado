// Brand logos for agents and model makers, from @lobehub/icons-static-svg (MIT), bundled with Pado.
// Logos are trademarks of their owners and only identify which product or model is meant.
import { useSetting } from "../editor/useSetting";
import claudecode from "@lobehub/icons-static-svg/icons/claudecode.svg?raw";
import claudecodeColor from "@lobehub/icons-static-svg/icons/claudecode-color.svg?raw";
import codex from "@lobehub/icons-static-svg/icons/codex.svg?raw";
import codexColor from "@lobehub/icons-static-svg/icons/codex-color.svg?raw";
import antigravity from "@lobehub/icons-static-svg/icons/antigravity.svg?raw";
import antigravityColor from "@lobehub/icons-static-svg/icons/antigravity-color.svg?raw";
import opencode from "@lobehub/icons-static-svg/icons/opencode.svg?raw";
import ollama from "@lobehub/icons-static-svg/icons/ollama.svg?raw";
import lmstudio from "@lobehub/icons-static-svg/icons/lmstudio.svg?raw";
import githubcopilot from "@lobehub/icons-static-svg/icons/githubcopilot.svg?raw";
import anthropic from "@lobehub/icons-static-svg/icons/anthropic.svg?raw";
import openai from "@lobehub/icons-static-svg/icons/openai.svg?raw";
import google from "@lobehub/icons-static-svg/icons/google.svg?raw";
import googleColor from "@lobehub/icons-static-svg/icons/google-color.svg?raw";
import qwen from "@lobehub/icons-static-svg/icons/qwen.svg?raw";
import qwenColor from "@lobehub/icons-static-svg/icons/qwen-color.svg?raw";
import deepseek from "@lobehub/icons-static-svg/icons/deepseek.svg?raw";
import deepseekColor from "@lobehub/icons-static-svg/icons/deepseek-color.svg?raw";
import meta from "@lobehub/icons-static-svg/icons/meta.svg?raw";
import metaColor from "@lobehub/icons-static-svg/icons/meta-color.svg?raw";
import mistral from "@lobehub/icons-static-svg/icons/mistral.svg?raw";
import mistralColor from "@lobehub/icons-static-svg/icons/mistral-color.svg?raw";
import moonshot from "@lobehub/icons-static-svg/icons/moonshot.svg?raw";
import zhipu from "@lobehub/icons-static-svg/icons/zhipu.svg?raw";
import zhipuColor from "@lobehub/icons-static-svg/icons/zhipu-color.svg?raw";
import grok from "@lobehub/icons-static-svg/icons/grok.svg?raw";
import microsoft from "@lobehub/icons-static-svg/icons/microsoft.svg?raw";
import microsoftColor from "@lobehub/icons-static-svg/icons/microsoft-color.svg?raw";
import nvidia from "@lobehub/icons-static-svg/icons/nvidia.svg?raw";
import nvidiaColor from "@lobehub/icons-static-svg/icons/nvidia-color.svg?raw";
import cursor from "@lobehub/icons-static-svg/icons/cursor.svg?raw";
import windsurf from "@lobehub/icons-static-svg/icons/windsurf.svg?raw";
import trae from "@lobehub/icons-static-svg/icons/trae.svg?raw";
import traeColor from "@lobehub/icons-static-svg/icons/trae-color.svg?raw";
import kiro from "@lobehub/icons-static-svg/icons/kiro.svg?raw";
import kiroColor from "@lobehub/icons-static-svg/icons/kiro-color.svg?raw";
// simple-icons (CC0) for editors lobehub doesn't draw; their paths have no fill, so it's added.
import vscodiumRaw from "simple-icons/icons/vscodium.svg?raw";
import jetbrainsRaw from "simple-icons/icons/jetbrains.svg?raw";
import zedRaw from "simple-icons/icons/zedindustries.svg?raw";
import positRaw from "simple-icons/icons/posit.svg?raw";
const filled = (svg: string) => svg.replace("<svg ", '<svg fill="currentColor" width="1em" height="1em" ').replace(/<title>.*?<\/title>/, "");

const SVG: Record<string, { mono: string; color?: string }> = {
  "claudecode": { mono: claudecode, color: claudecodeColor },
  "codex": { mono: codex, color: codexColor },
  "antigravity": { mono: antigravity, color: antigravityColor },
  "opencode": { mono: opencode },
  "ollama": { mono: ollama },
  "lmstudio": { mono: lmstudio },
  "githubcopilot": { mono: githubcopilot },
  "anthropic": { mono: anthropic },
  "openai": { mono: openai },
  "google": { mono: google, color: googleColor },
  "qwen": { mono: qwen, color: qwenColor },
  "deepseek": { mono: deepseek, color: deepseekColor },
  "meta": { mono: meta, color: metaColor },
  "mistral": { mono: mistral, color: mistralColor },
  "moonshot": { mono: moonshot },
  "zhipu": { mono: zhipu, color: zhipuColor },
  "grok": { mono: grok },
  "microsoft": { mono: microsoft, color: microsoftColor },
  "nvidia": { mono: nvidia, color: nvidiaColor },
  // Editors, for importing settings from them.
  "cursor": { mono: cursor },
  "windsurf": { mono: windsurf },
  "trae": { mono: trae, color: traeColor },
  "kiro": { mono: kiro, color: kiroColor },
  "vscodium": { mono: filled(vscodiumRaw) },
  "jetbrains": { mono: filled(jetbrainsRaw) },
  "zed": { mono: filled(zedRaw) },
  "posit": { mono: filled(positRaw) },
};

/** Agent (or runtime) id → logo. Agents not listed get a letter. */
const AGENT_LOGO: Record<string, string> = {
  claude: "claudecode",
  codex: "codex",
  antigravity: "antigravity",
  opencode: "opencode",
  ollama: "ollama",
  lmstudio: "lmstudio",
  copilot: "githubcopilot",
};

/** Model name → the company that made it, by the words model names carry. */
const MAKERS: [RegExp, string][] = [
  [/claude|opus|sonnet|haiku/i, "anthropic"],
  [/gpt|o[134]-|openai|codex/i, "openai"],
  [/gemini|gemma/i, "google"],
  [/qwen|qwq/i, "qwen"],
  [/deepseek/i, "deepseek"],
  [/llama|meta/i, "meta"],
  [/mistral|mixtral|codestral|devstral|magistral/i, "mistral"],
  [/kimi|moonshot/i, "moonshot"],
  [/glm|zhipu/i, "zhipu"],
  [/grok/i, "grok"],
  [/phi-?\d/i, "microsoft"],
  [/nemotron/i, "nvidia"],
];

/** Logos whose brand rules do not allow a single-color version; in mono mode they are left out. */
const NO_MONO = new Set(["google"]);

export const agentLogo = (agentId: string) => AGENT_LOGO[agentId];
export const makerLogo = (model: string) => MAKERS.find(([re]) => re.test(model))?.[1];

/**
 * A brand logo, drawn by one rule everywhere: single color (the text color) by default, the
 * brand's own colors when "pado.appearance.colorLogos" is on. Returns null when there is no logo
 * to show, so callers fall back to a letter or to the name alone.
 */
export function BrandLogo({ name, size = 14, className }: { name: string | undefined; size?: number; className?: string }) {
  const color = useSetting("pado.appearance.colorLogos", false);
  const svg = name ? SVG[name] : undefined;
  if (!svg || (!color && NO_MONO.has(name!))) return null;
  // Brands without a color version are single-color by design.
  const markup = color ? svg.color ?? svg.mono : svg.mono;
  return (
    <span
      className={"brand-logo" + (className ? ` ${className}` : "")}
      style={{ fontSize: size }}
      aria-hidden="true"
      // Bundled SVG files from @lobehub/icons-static-svg (MIT), not user content.
      dangerouslySetInnerHTML={{ __html: markup }}
    />
  );
}
