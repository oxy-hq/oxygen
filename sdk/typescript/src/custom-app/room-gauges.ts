// What a room counts: how much it may still say, and how far the platform is.

const PINGS_KEPT = 5;
const PONG_WITHIN_MS = 10_000;

/** Messages a second, and how many at once: under the platform's 20 and 60, past which it hangs up. */
export const PER_SECOND = 16;
export const BURST = 40;

export class Pace {
  private left = BURST;
  private at = performance.now();

  allows(): boolean {
    const now = performance.now();
    this.left = Math.min(BURST, this.left + ((now - this.at) / 1000) * PER_SECOND);
    this.at = now;
    if (this.left < 1) return false;
    this.left -= 1;
    return true;
  }
}

/** One question at a time; the middle of the last few answers. */
export class Pings {
  private count = 0;
  private took: number[] = [];
  private asked: { n: number; at: number } | null = null;

  /** Asked long ago and never answered: the connection died without saying so. */
  get unanswered(): boolean {
    return this.asked !== null && performance.now() - this.asked.at >= PONG_WITHIN_MS;
  }

  ask(say: (text: string) => boolean): void {
    if (this.asked) return;
    this.count += 1;
    if (say(`{"t":"ping","n":${this.count}}`))
      this.asked = { n: this.count, at: performance.now() };
  }

  /** The ping now, or null when `n` is not what was asked. */
  answer(n: number): number | null {
    if (this.asked?.n !== n) return null;
    this.took = [...this.took, performance.now() - this.asked.at].slice(-PINGS_KEPT);
    this.asked = null;
    const sorted = [...this.took].sort((a, b) => a - b);
    return Math.round(sorted[Math.floor(sorted.length / 2)]);
  }
}
