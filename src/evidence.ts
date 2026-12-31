import type { EvidenceCheck } from "./backend";
import { byId, create } from "./dom";
import { count, formatNumber } from "./text";

export interface Verdict {
  /** `unknown`: nothing changed, but anyone may have signed it. */
  readonly state: "passed" | "unknown" | "failed";
  readonly title: string;
  readonly details: readonly string[];
}

export function describeCheck(check: EvidenceCheck): Verdict {
  const { signer, publicKey, intact, changed, missing } = check;
  const details: string[] = [];
  if (changed.length > 0) details.push(`Changed: ${changed.join(", ")}`);
  if (missing.length > 0) details.push(`Missing: ${missing.join(", ")}`);
  if (publicKey !== "") details.push(`Public key: ${publicKey}`);
  if (signer === "nobody") {
    const title = "Failed: the record was changed, or never signed. Don’t trust what it says.";
    return { state: "failed", title, details };
  }
  if (changed.length + missing.length > 0) {
    const problems = `${count(changed.length, "file")} changed, ${formatNumber(missing.length)} missing`;
    return { state: "failed", title: `Failed: ${problems}. The record itself is intact.`, details };
  }
  if (signer === "anotherComputer") {
    const title = `${count(intact, "file")} match the record, but its signer is unknown. Compare the key below with the one you were given.`;
    return { state: "unknown", title, details };
  }
  const title = `Passed: ${count(intact, "file")} match the record signed on this computer.`;
  return { state: "passed", title, details };
}

export function showCheck(check: EvidenceCheck): void {
  const { state, title, details } = describeCheck(check);
  const box = byId("evidence-check", HTMLElement);
  box.hidden = false;
  box.dataset["state"] = state;
  box.replaceChildren(
    create("strong", "", title),
    ...details.map((detail) => create("span", "", detail)),
  );
}
