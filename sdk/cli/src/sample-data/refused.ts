/** A question the platform would not answer either, with the platform's own words. */
export class Refused extends Error {
  readonly status = 400;

  constructor(
    message: string,
    /** The word the platform's answer names it by, where it has one. */
    readonly code?: string
  ) {
    super(message);
    this.name = "Refused";
  }
}
