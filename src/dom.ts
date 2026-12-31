/** Finds an element of `index.html`, checking that it has the expected type. */
export function byId<T extends HTMLElement>(id: string, type: new () => T): T {
  const element = document.getElementById(id);
  if (!(element instanceof type)) throw new Error(`#${id} is missing from index.html`);
  return element;
}

export function setText(id: string, text: string): void {
  byId(id, HTMLElement).textContent = text;
}

export function create<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className = "",
  ...children: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  element.className = className;
  element.append(...children);
  return element;
}

export function createSvg<K extends keyof SVGElementTagNameMap>(
  tag: K,
  attributes: Readonly<Record<string, string>>,
): SVGElementTagNameMap[K] {
  const element = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [name, value] of Object.entries(attributes)) element.setAttribute(name, value);
  return element;
}

/** Copies a symbol drawn in `index.html`. */
export function icon(name: string): SVGSVGElement {
  const element = createSvg("svg", { class: "icon", "aria-hidden": "true" });
  element.append(createSvg("use", { href: `#icon-${name}` }));
  return element;
}

export function onClick(element: HTMLElement, action: () => Promise<void> | void): void {
  element.addEventListener("click", () => {
    void action();
  });
}

/** Reads the chosen value of a radio group or a select, checked against `options`. */
export function choice<T extends string>(
  form: HTMLFormElement,
  name: string,
  options: readonly T[],
): T {
  const value = new FormData(form).get(name);
  const option = options.find((candidate) => candidate === value);
  if (option === undefined) throw new Error(`${name} has no valid choice`);
  return option;
}
