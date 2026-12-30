/** Makes the elements of the report. What an app said is only ever text in them. */

type Child = Node | string | false | null | undefined;

interface Props {
  class?: string;
  /** A press on it. */
  press?: () => void;
  [name: string]: string | number | boolean | (() => void) | undefined;
}

/** One element, with its attributes and what is in it. */
export function h<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  { press, ...attributes }: Props = {},
  ...children: Child[]
): HTMLElementTagNameMap[K] {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(attributes)) {
    if (value !== undefined && value !== false) element.setAttribute(name, String(value));
  }
  if (press) element.addEventListener("click", press);
  element.append(...children.filter((child): child is Node | string => Boolean(child)));
  return element;
}
