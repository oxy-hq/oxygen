/**
 * Every test run gets a temporary folder and an `oxyc` cache of its own, and
 * takes both away when it ends.
 *
 * The tests make thousands of small folders (copies of the made-up shop, git
 * repositories, builds). Each test would have to remember to remove its own; one
 * that forgets, or that fails half-way, leaves them on the machine for good. And
 * a command under test must never write into the cache of the person who runs
 * the tests.
 */

import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

export default function ownFolders(): () => void {
  const folder = mkdtempSync(join(tmpdir(), "oxyc-tests-"));
  process.env.TMPDIR = folder;
  process.env.OXYC_CACHE_DIR = join(folder, "cache");
  return () => rmSync(folder, { recursive: true, force: true, maxRetries: 3 });
}
