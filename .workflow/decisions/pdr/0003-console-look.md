# PDR-0003: Console look for the web UI

Status: Accepted

## Context

The web UI looked like most generated dashboards: rounded cards, pill
badges and a system font. It was clear, but it had no character of its own.
The retro control-room screens in the
[Evangelion UI kit](https://www.ff.bio/ui/evangelion) (MIT) were proposed as
inspiration, on the condition that the UI stays easy to use and carries no
decoration for its own sake: no Japanese text, dials or fake readouts.

## Decision

1. **A control-room console in dark; its printed manual in light.** Dark is
   a CRT: near-black, amber phosphor text and lines, taken from the
   "Evangelion CRT" theme in Silt. Light uses the same layout on paper, with
   dark ink and a burnt amber dark enough to read. sietch has these two
   schemes only, not a theme system.
2. **One corner rule: cut and bracket.** Every framed thing (panels,
   readouts, notices, buttons, fields, menus, dialogs, plates, the progress
   bar and its segments, the busy indicator's blocks) has its top-left and
   bottom-right corners cut on the diagonal and a short bracket on the other
   two. Frames are dim; the cuts and brackets carry the bright highlight.
   The cut scales with size: 12px on panels, 9px on readouts and notices,
   7px on buttons and fields, 5px on plates and the progress bar. Lamps and
   counts stay plain rectangles, so status never looks like a control. No
   rounded corners anywhere.
3. **Plates mark sections.** A device's name and the Queue's sections sit on
   a solid plate; this computer's plate is lit.
4. **Four typefaces with fixed jobs.** Labels, headings, navigation and
   buttons use condensed capitals (Barlow Condensed). Text people read uses
   Barlow. Times, sizes and paths use JetBrains Mono. The big readout
   numbers and counts use Share Tech Mono. All ship with the app, so the UI
   never asks a third party for fonts.
5. **Status is a lamp plus a word.** A status shows a small 10×6 lamp next
   to a word, never colour alone; in dark it glows. A hollow lamp means
   "nothing yet". Busy work shows four cut blocks with the lit one stepping
   round, beside a bar of cut segments.
6. **Ornament only where it carries state.** Glow marks what is active: the
   current page, the primary button, a running backup. Hazard stripes run
   across the top of failures and warnings that need action, and nowhere
   else. The faint scanlines and phosphor bloom in dark are the one purely
   decorative touch.
7. **Summary before detail.** Overview opens with readouts (backed up,
   failing, overdue, running) before the per-device panels.

## Rationale

- The amber console builds on the spice accent sietch already used, so the
  look is a sharpening, not a rebrand.
- Limiting glow and stripes to state keeps them meaningful: if everything
  glows, nothing stands out.
- One corner rule used everywhere reads as a deliberate design; the same
  cut on a 6px block and a 1000px panel ties the screen together without
  adding things to look at.
- Cutting corners keeps frames from feeling boxy without going soft.
- Condensed capitals are only for short labels; long text stays in a normal
  sans-serif so it stays readable.

## Consequences

- New screens follow these rules; mockups use the tokens in
  `web/src/styles.css`.
- Small things clip their corners with `clip-path`, so they lose outer
  shadows; glows are drawn inset. Focus outlines are drawn inside the frame.
- Cards paint their cut corners in the colour underneath (`--under`)
  instead of clipping, because clipping would also cut off menus that open
  out of them.
- Fields can't hold pseudo-elements, so their cuts and brackets are
  background layers.
- The tokens keep their names (`--accent`, `--border`, `--bad-soft`, ...),
  so pages don't need their own colours.

## Related records

- [#106: Console look for the web UI](https://github.com/ofweb/sietch/issues/106)
