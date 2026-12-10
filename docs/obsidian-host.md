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
