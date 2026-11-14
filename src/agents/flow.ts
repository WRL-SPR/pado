// Flows (engine 4): a task's browser actions, as the verification gate's relay saw them, turned into
// a draft Playwright script and the SKILL.md that says when to use it and what it needs. The rules
// are pado-core's (`flows`), shared with the native app; this file only asks for them.
import { invoke } from "@tauri-apps/api/core";

export type Step = Record<string, unknown>;

export interface Draft {
  skillMd: string;
  flowJs: string;
  inputs: { name: string; secret: boolean; example?: string }[];
}

/** A draft flow from recorded steps. The first page opened becomes the `url` input. */
export const draftFlow = (name: string, description: string, steps: Step[]) => invoke<Draft>("flow_draft", { name, description, steps });

/** A flow's inputs, read back from the "## 입력값" list of its SKILL.md (as the draft writes it). */
export const flowInputs = (skillMd: string) => invoke<Draft["inputs"]>("flow_inputs", { skillMd });
