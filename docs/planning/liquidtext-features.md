# LiquidText-style features for StudyCraft

Status: idea capture. Nothing here is built or approved yet. Ideas are recorded in the owner's
words where possible. Open questions are marked **Open**.

## Base

- StudyCraft is a fork of NoteCraft (MIT OR Apache-2.0). Original notices are kept.
- Desktop first. Web viewer integration comes after the desktop app runs smoothly.

## Feature list

### 1. Excerpt cards
- A paragraph or a selection is copied from a page into its own box on the canvas.
- The box records its source (page, paragraph anchor) through Linked Notes.
- Cards can be dragged freely and deleted without touching the source.
- Status: first tests written in the excerpt-card work (see the note at the end).

### 2. Embedded PDF box (revised)
- A PDF is imported as its own box on the page, anchored where it was placed. The box shows the
  PDF itself, rendered by the PDF engine, so the text is the PDF's own text. No text overlay and
  no alignment work.
- The box does not move while you select text inside it. It moves only by its drag handle.
- Selection header: when text is selected, a header appears above the selection with:
  - annotation tools (highlight and similar; exact list open), and
  - a hand, the drag handle, to pick up the selection and drag it onto the canvas as an excerpt
    card (feature 1).
- The owner believes LiquidText has a similar header with a drag handle. Not verified.
- Dragging the hand moves the box and the selected text together.
- PDF engine: the owner has no preference. Criteria: lightweight first, then the most
  functionality. Choose it during the spike. Candidates are in the NoteCraft repo's docs/spikes.
- OCR for scanned PDFs: the owner wants OCR from PdfCraft if it can be brought in, so StudyCraft
  needs no other tools. NoteCraft already has an OCR crate (`crates/ocr`), so compare the two
  first. Checked: both use the same engine, `ocrs` (pure Rust, MIT or Apache-2.0), with the same
  models, which are CC-BY-SA-4.0 and need attribution (listed in PdfCraft's `ATTRIBUTION.toml`).
  So the OCR code is already in both projects, and nothing new needs importing.
  **Open:** confirm which copy to start from.

### 3. Owner's ideas
- (add here)

## Notes

- Excerpt-card work is on NoteCraft's branch `feat/excerpt-cards`, uncommitted, with
  `crates/model/src/excerpt.rs` and a stub. The tests are not yet run.
