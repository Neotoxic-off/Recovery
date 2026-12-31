import { byId, onClick, setText } from "./dom";

export const STEPS = ["source", "method", "scan", "files", "destination", "result"] as const;
export type Step = (typeof STEPS)[number];

/** What was done so far, which decides the steps that make sense. */
export interface Progress {
  /** A disk image or a saved scan goes straight to its scan. */
  readonly hasMethod: boolean;
  readonly hasScan: boolean;
  readonly found: number;
  readonly chosen: number;
  readonly recovered: number;
}

export function openSteps(progress: Progress): Step[] {
  const { hasMethod, hasScan, found, chosen, recovered } = progress;
  const isOpen: Readonly<Record<Step, boolean>> = {
    source: true,
    method: hasMethod,
    scan: hasScan,
    files: found > 0,
    destination: chosen > 0,
    result: recovered > 0,
  };
  return STEPS.filter((step) => isOpen[step]);
}

/** Where Back leads, or `null` on the first step. */
export function stepBefore(step: Step, open: readonly Step[]): Step | null {
  return open.findLast((candidate) => STEPS.indexOf(candidate) < STEPS.indexOf(step)) ?? null;
}

/** The button that moves forward. */
export interface Next {
  readonly label: string;
  readonly isReady: boolean;
  /** Why it is not ready. */
  readonly hint?: string;
}

/** One question at a time: shows a step, the way there and the buttons around it. */
export class Wizard {
  current: Step = "source";
  private open: readonly Step[] = ["source"];
  private readonly back = byId("back", HTMLButtonElement);
  private readonly next = byId("next", HTMLButtonElement);

  constructor(onOpen: (step: Step) => void, onNext: () => Promise<void>) {
    onClick(this.next, onNext);
    onClick(this.back, () => {
      const previous = stepBefore(this.current, this.open);
      if (previous !== null) onOpen(previous);
    });
    for (const step of STEPS) {
      onClick(byId(`step-${step}`, HTMLButtonElement), () => {
        onOpen(step);
      });
    }
    document.addEventListener("keydown", ({ key, target }) => {
      const isCard = target instanceof HTMLElement && target.matches(".card input");
      if (key === "Enter" && isCard) this.next.click();
    });
  }

  show(step: Step): void {
    this.current = step;
    for (const name of STEPS) {
      byId(`page-${name}`, HTMLElement).hidden = name !== step;
      byId(`step-${name}`, HTMLButtonElement).ariaCurrent = name === step ? "step" : null;
    }
    for (const actions of document.querySelectorAll<HTMLElement>(".actions")) {
      actions.hidden = actions.dataset["step"] !== step;
    }
    // Screen readers start with the question of the step.
    document.querySelector<HTMLElement>(`#page-${step} h1`)?.focus();
  }

  update(open: readonly Step[], next: Next, isBusy: boolean): void {
    this.open = open;
    for (const step of STEPS) {
      const button = byId(`step-${step}`, HTMLButtonElement);
      const isPast = STEPS.indexOf(step) < STEPS.indexOf(this.current);
      button.disabled = isBusy || !open.includes(step);
      button.classList.toggle("done", isPast && open.includes(step));
    }
    this.back.hidden = this.current === "source";
    this.back.disabled = isBusy;
    setText("next", next.label);
    this.next.disabled = isBusy || !next.isReady;
    this.next.title = next.isReady ? "" : (next.hint ?? "");
    for (const button of document.querySelectorAll<HTMLButtonElement>(".actions button")) {
      button.disabled = isBusy && button.id !== "stop";
    }
  }
}
