/** Past this a read of an app's `oxy-app.json` gives up, and callers go without it. */
export const BUILD_MANIFEST_TIMEOUT_MS = 5_000;

/**
 * An app's production build, read from the app itself rather than the API: the
 * console's routes carry the manifest's identity fields only. The file is served by the
 * app's host, beside its icon and card art (`icon_url` is `<url><manifest.icon>`), so
 * this is a plain `fetch` with the session cookie, which is what bundle traffic
 * authenticates with, and not the API client.
 */
export const AppBuildManifestService = {
  /**
   * The build's `oxy-app.json` as JSON, or `null` when it cannot be read: a viewer the
   * app's gate refuses, or a bundle without the file (an app host answers its HTML shell
   * for any path). Network errors and the timeout reject.
   */
  async read(appUrl: string): Promise<unknown> {
    const url = new URL("oxy-app.json", new URL(appUrl, window.location.href));
    const response = await fetch(url, {
      credentials: "include",
      headers: { Accept: "application/json" },
      signal: AbortSignal.timeout(BUILD_MANIFEST_TIMEOUT_MS)
    });
    if (!response.ok || !response.headers.get("content-type")?.includes("json")) {
      return null;
    }
    return response.json();
  }
};
