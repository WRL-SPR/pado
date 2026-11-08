// Every agent's models in one shape, for the model picker: what each can run, what is chosen,
// its thinking levels when it has them, and why an agent can't be used right now.
import { loadSettings, saveSettings, type AgentInfo } from "./agents";
import { optionPrefs, readJson, rememberedOptions, rememberOption, writeJson } from "./prefs";
import { cliOptions, type SessionOption } from "./session";

export interface PickModel {
  value: string;
  label: string;
  note?: string;
}

export interface PickGroup {
  agentId: string;
  label: string;
  /** 구독 / 로컬 / API 키 / 무료 / 직접 추가 */
  badge: string;
  ready: boolean;
  /** Why it can't be used, and that the agent page fixes it. */
  reason?: string;
  /** The option the model choice is written to ("local" for Ollama / LM Studio). */
  modelOption?: string;
  models: PickModel[];
  current: string;
  thinking?: { option: string; choices: PickModel[]; current: string };
  /** Shown when the list will only be known after a first conversation. */
  hint?: string;
}

const BADGE: Record<string, string> = {
  claude: "구독", codex: "구독", antigravity: "구독", copilot: "구독", opencode: "무료·API",
};

const isModel = (o: SessionOption) => o.category === "model" || o.id === "model";
const isThinking = (o: SessionOption) => o.category === "thought_level" || o.id === "effort" || o.id === "thought_level";

/** Builds a group from an agent's options (from a live session, or remembered for a new one). */
export function groupFrom(agent: Pick<AgentInfo, "id" | "label" | "group">, options: SessionOption[], ready = true, reason?: string): PickGroup {
  const model = options.find(isModel);
  const thinking = options.find(isThinking);
  return {
    agentId: agent.id,
    label: agent.label,
    badge: agent.group === "local" ? "로컬" : agent.group === "custom" ? "직접 추가" : BADGE[agent.id] ?? "",
    ready,
    reason,
    modelOption: model?.id,
    models: model ? model.choices : [{ value: "", label: "기본 모델" }],
    current: model?.value ?? "",
    thinking: thinking && { option: thinking.id, choices: thinking.choices, current: thinking.value },
    // ACP agents list their models once connected; the CLIs (Codex here) simply use their own default.
    hint: model || agent.id === "claude" || agent.id === "codex" ? undefined : "한 번 대화하면 고를 수 있는 모델이 여기 나와요",
  };
}

/** The picker's groups for starting a new task, from what each agent offered last time. */
export function catalog(agents: AgentInfo[]): PickGroup[] {
  return agents.map((a) => {
    const reason = a.status === "ready" ? undefined : a.note ?? "아직 쓸 수 없어요";
    if (a.group === "local")
      return {
        ...groupFrom(a, [], a.status === "ready", reason),
        modelOption: "local",
        models: (a.models ?? []).map((m) => ({ value: m, label: m, note: a.modelNotes?.[m] })),
        current: a.model ?? "",
        hint: a.models?.length ? undefined : reason,
      };
    const options = a.kind === "claude" || a.kind === "codex" ? cliOptions(a.kind) : rememberedOptions(a.id);
    return groupFrom(a, options, a.status === "ready", reason);
  });
}

/** Chooses a model for an agent's next conversations. */
export function chooseModel(group: PickGroup, value: string) {
  if (group.modelOption === "local") {
    const s = loadSettings();
    saveSettings({ ...s, models: { ...s.models, [group.agentId]: value } });
  } else if (group.modelOption) rememberOption(group.agentId, group.modelOption, value);
  pushRecent(group.agentId, value);
}

export function chooseThinking(group: PickGroup, value: string) {
  if (group.thinking) rememberOption(group.agentId, group.thinking.option, value);
}

export interface Recent {
  agentId: string;
  value: string;
}

const RECENT = "pado.recentModels";

export const recentModels = () => readJson<Recent[]>(RECENT, []);

function pushRecent(agentId: string, value: string) {
  const list = recentModels().filter((r) => !(r.agentId === agentId && r.value === value));
  writeJson(RECENT, [{ agentId, value }, ...list].slice(0, 5));
}

/** The label of what is chosen, for the chip: "Claude Sonnet 5.5 · Low". */
export function chosenLabel(group: PickGroup) {
  const model = group.models.find((m) => m.value === group.current);
  const thinking = group.thinking?.choices.find((c) => c.value === group.thinking!.current);
  return [model && model.value ? model.label : "기본 모델", thinking && thinking.value ? thinking.label : ""].filter(Boolean).join(" · ");
}

export { optionPrefs };
