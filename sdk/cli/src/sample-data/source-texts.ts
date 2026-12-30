/**
 * The texts in quotes and backticks of a source file, as its author wrote
 * them: comments are passed over, and a template that holds other templates
 * stays in one piece.
 */

/** Where `text` comes next, or the end of the source. */
const nextOf = (source: string, text: string, from: number): number => {
  const at = source.indexOf(text, from);
  return at < 0 ? source.length : at;
};

/** A pattern such as `/'/g`, whose quotes open no text. Behind a name or a number a slash divides. */
const PATTERN =
  /(?<=(?:^|[(,=:[!&|?{};]|\breturn|=>)\s*)\/(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\\n[])+\//y;

class Scanner {
  readonly texts: string[] = [];

  constructor(private readonly source: string) {}

  /** Goes on after a text in plain quotes, which ends on its own line. */
  private quoted(from: number, quote: string): number {
    let at = from;
    while (at < this.source.length && this.source[at] !== quote) {
      if (this.source[at] === "\n") return at;
      at += this.source[at] === "\\" ? 2 : 1;
    }
    this.texts.push(this.source.slice(from, at));
    return at + 1;
  }

  /** Goes on after a template, and takes in the texts inside its `${…}` as well. */
  private template(from: number): number {
    let at = from;
    while (at < this.source.length && this.source[at] !== "`") {
      if (this.source.startsWith("${", at)) at = this.code(at + 2, true);
      else at += this.source[at] === "\\" ? 2 : 1;
    }
    this.texts.push(this.source.slice(from, at));
    return at + 1;
  }

  /** Where the code goes on after what stands at `at`: a text, a comment or one sign. */
  private after(at: number): number {
    const sign = this.source[at] as string;
    if (sign === "`") return this.template(at + 1);
    if (sign === '"' || sign === "'") return this.quoted(at + 1, sign);
    if (this.source.startsWith("/*", at)) return nextOf(this.source, "*/", at + 2) + 2;
    if (this.source.startsWith("//", at)) return nextOf(this.source, "\n", at);
    PATTERN.lastIndex = at;
    return PATTERN.test(this.source) ? PATTERN.lastIndex : at + 1;
  }

  /** Reads code: to the end, or `inside` a template to the brace that closes it. */
  code(from: number, inside = false): number {
    let at = from;
    for (let depth = 1; at < this.source.length; ) {
      if (this.source[at] === "{") depth++;
      if (this.source[at] === "}") depth--;
      if (inside && depth === 0) return at + 1;
      at = this.after(at);
    }
    return at;
  }
}

export function textsIn(source: string): string[] {
  const scanner = new Scanner(source);
  scanner.code(0);
  return scanner.texts;
}
