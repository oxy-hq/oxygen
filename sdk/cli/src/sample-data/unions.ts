/** Puts names that mean the same into one group. */
export class Unions {
  private readonly above = new Map<string, string>();

  /** The name of the group `name` is in: its own as long as it was joined with no other. */
  of(name: string): string {
    const above = this.above.get(name);
    return above === undefined ? name : this.of(above);
  }

  join(a: string, b: string): void {
    const [first, second] = [this.of(a), this.of(b)];
    if (first !== second) this.above.set(second, first);
  }
}
