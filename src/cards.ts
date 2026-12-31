import { create, icon } from "./dom";

/** An answer to the question of a step. */
export interface Card<T> {
  readonly value: T;
  readonly icon: string;
  readonly title: string;
  readonly details: string;
  readonly isDisabled?: boolean;
}

/** Radio buttons drawn as cards, `name` being the same for all those of a question. */
export function cards<T>(
  name: string,
  choices: readonly Card<T>[],
  isChosen: (value: T) => boolean,
  onChoose: (value: T) => void,
): HTMLLabelElement[] {
  return choices.map((choice) => {
    const input = create("input");
    input.type = "radio";
    input.name = name;
    input.disabled = choice.isDisabled === true;
    input.checked = isChosen(choice.value);
    input.addEventListener("change", () => {
      onChoose(choice.value);
    });
    const text = create("span", "", create("strong", "", choice.title), choice.details);
    return create("label", "card", input, icon(choice.icon), text);
  });
}
