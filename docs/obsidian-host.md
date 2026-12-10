# NoteCraft in Obsidian: host bridge (design)

Status: draft, branch `obsidian`. Nothing here is built or tested yet.

## Shape

Same pattern as PdfCraft for Obsidian (`Azurehawke/obsidian-pdfcraft`):

- The plugin downloads one bundle with NoteCraft's web build (wasm + glue + page), checks its
  SHA-256 fingerprint, and stores it in the plugin folder.
- The bundle runs in an iframe on Obsidian's own origin, via `blob:` URLs and an inline-style page
  (Obsidian's CSP allows inline styles, not blob stylesheets).
- The app never touches the vault. It asks the parent through `postMessage`; the plugin does every
  read and write with Obsidian's vault API.

## What differs from PdfCraft

PdfCraft edits one file. A NoteCraft notebook is a folder tree: notebooks, sections, groups, and
pages (`index.html` or `index.md` plus `assets/`). So the bridge works on paths inside a root folder,
not on one file.

## Bridge protocol (proposed)

Parent to app (after `ready`):
- `nc:root` `{ root }`: the notebook root folder in the vault.

App to parent (request/response, every request has an `id`):
- `nc:list` `{ id, path }` -> `{ id, entries: [{ name, kind: "file"|"dir", size, mtime }] }`
- `nc:read` `{ id, path }` -> `{ id, bytes }` (transferred, not copied)
- `nc:write` `{ id, path, bytes }` -> `{ id, ok }`
- `nc:remove` `{ id, path }` -> `{ id, ok }`
- `nc:mkdir` `{ id, path }` -> `{ id, ok }`
- `nc:rename` `{ id, from, to }` -> `{ id, ok }`

Rules the parent enforces:
- Every path is relative to the root; `..`, absolute paths and backslashes are refused.
- Writes go only under the root.
- Paths are checked before Obsidian is called, so the app can't reach other vault files.

Parent to app (unsolicited): `nc:changed` `{ paths }` when Syncthing or another app changes files
under the root, so the app can reload.

## Saving (decided by the owner, 2026-12-10)

- After a change, the app waits about one second with no further edits, then writes only the
  page that changed (`nc:write`).
- Closing a page or the tab saves right away, without waiting for the pause.

## Open items

- Unsaved changes on close: saved automatically (decided by the owner, 2026-12-10). Unlike PdfCraft, which discards them.
- Save As for pages (copy a page folder, including `assets/`).
- Password-protected sections: left out of the Obsidian build (decided by the owner, 2026-12-10).
- Testing: the wasm build can't run in this sandbox. The first check is CI.

## Implementation plan (option A: through the existing patch files)

The web app is not tracked in this repository. The web build creates `apps/notecraft-web` from
`.github/web-build/web.diff` (new files) and `.github/web-build/patches.yaml` (edits to existing
files). The bridge goes in through those two files.

Storage: the store reads and writes through the `Vault` trait in `crates/store/src/fs.rs` (the
storage seam on `feat/storage-seam`). The web build can install its own `Vault` with `set_vault`.

Key constraint: `Vault` is synchronous, and messages to the plugin are asynchronous. So the bridge
holds the whole notebook in memory:
1. On start, the plugin sends the full file list and contents under the root.
2. Reads come from memory and never wait on the plugin.
3. Writes update memory at once and go into a queue that the plugin drains asynchronously
   (the autosave pause from above applies to that queue).
4. The plugin acknowledges each write. A failed write stays in the queue and shows a notice.

Steps:
- Step 1: a `BridgeVault` (memory copy plus write queue) as a new file in `web.diff`.
- Step 2: a `patches.yaml` entry that installs it at web start, in place of the session-only host.
- Step 3: the plugin side: load the bundle, send the tree, and drain the queue (`src/bridge.ts`
  already handles the requests).
- Each step needs a build on the server (about 10 minutes) and a test in the browser.

## Step 2 findings (2026-12-10)

- The web app's entry (`apps/notecraft-web/src/main.rs`, from `web.diff`) is built around
  Playground: notebooks live in the in-memory folder `/NoteCraft` (`crates/model/src/playground.rs`),
  and changes are copied to and from the page through `globalThis.playgroundFiles`.
- That hook is a file bridge already. The Obsidian plugin could implement the same hook, which
  would be less work than a new message protocol. Decide before writing step 2:
  (a) replace the Playground in-memory folder with `BridgeVault` and keep Playground's hook only
  for its own features, or (b) keep `playgroundFiles` and feed it from the plugin.
- Not started in code. Needs a read of `crates/model/src/playground.rs` and the `playgroundFiles`
  callers in `web.diff` first.

## Decision for step 2 (2026-12-10): use the existing page hook

The web app already has a persistence mode. When the page provides `playgroundFiles` with
`files`, `read`, `write` and `remove`, the app loads the notebook from them at start and writes
each change back. The plugin supplies those four functions, so the web app itself does not change.

- Plugin side: `src/playground.ts` in `Azurehawke/obsidian-notecraft` (tested).
- The app's paths `browser:/NoteCraft/...` map into the vault's NoteCraft folder.
- The app does not wait for writes, so the plugin runs all operations through one ordered queue.
- `crates/store` `BridgeVault` (step 1) is not needed on this route. It stays in the tree, unused.

Remaining: install the functions in the frame's page before the app starts (a parent-side
installer, plus a line in the frame's boot script), then test in Obsidian.
