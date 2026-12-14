# Vendored: `@rrweb/record` 2.2.2

`rrweb-record-2.2.2.umd.min.js` is `dist/record.umd.min.cjs` from the npm
package `@rrweb/record@2.2.2` (MIT, <https://github.com/rrweb-io/rrweb>), with
only its trailing `sourceMappingURL` comment removed (the map is not served).
`LICENSE-rrweb.txt` is the project's license, which the MIT terms require to
travel with the code.

Verified on 2026-11-30 against the registry's `dist.integrity`:
`sha512-/UkJQaMIDBKqoqIovVY0iIPyn9O2VLHhby+AoNI7PVmWdZBk6BEqYIAwangcXPpuTjGMIeFQIvPDPGDyet6a1Q==`.

It is served, concatenated after the license banner and before
`../recorder.js`, as `<app-base>/__oxy/replay.js` (`replay::script`). It defines
the global `rrwebRecord`; the recorder takes it and deletes the global.

To upgrade: download the new tarball, check its integrity against
`pnpm view @rrweb/record@<v> dist.integrity`, copy the same file, rename it to
the new version, update `replay::script::RRWEB_VERSION` and the player's
`rrweb` version in `web-app/package.json` together (the event format is shared).
