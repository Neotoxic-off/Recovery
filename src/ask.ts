import { byId, setText } from "./dom";

export interface Question {
  readonly title: string;
  readonly text: string;
  /** Label of the button that says yes. */
  readonly action: string;
}

/** Asks before something that cannot be undone. Escape means no. */
export async function ask({ title, text, action }: Question): Promise<boolean> {
  const dialog = byId("ask", HTMLDialogElement);
  if (dialog.open) return false;
  setText("ask-title", title);
  setText("ask-text", text);
  setText("ask-yes", action);
  dialog.returnValue = "";
  dialog.showModal();
  await new Promise((resolve) => {
    dialog.addEventListener("close", resolve, { once: true });
  });
  return dialog.returnValue === "yes";
}
