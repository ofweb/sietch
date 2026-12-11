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
   near-black with amber lines and amber accent. Light uses the same layout
   on paper, with dark ink and a burnt amber dark enough to read.
2. **Square corners and thin frames.** No rounded corners anywhere. Panels
   are framed by thin lines; a device's name sits in an angled tab on its
   panel's top edge.
3. **Three typefaces with fixed jobs.** Labels, headings, navigation and
   buttons use condensed capitals (Barlow Condensed). Text people read uses
   Barlow. Numbers, times, sizes and paths use JetBrains Mono. All three
   ship with the app, so the UI never asks a third party for fonts.
4. **Status is a lamp plus a word.** A status shows a small square lamp next
   to a word, never colour alone. A hollow lamp means "nothing yet".
5. **Ornament only where it carries state.** Glow marks what is active: the
   current page, the primary button, a running backup. Hazard stripes appear
   only on failures that need action. The faint scanlines in dark are the
   one purely decorative touch.
6. **Summary before detail.** Overview opens with readouts (backed up,
   failing, overdue, running) before the per-device panels.

## Rationale

- The amber console builds on the spice accent sietch already used, so the
  look is a sharpening, not a rebrand.
- Limiting glow and stripes to state keeps them meaningful: if everything
  glows, nothing stands out.
- Condensed capitals are only for short labels; long text stays in a normal
  sans-serif so it stays readable.

## Consequences

- New screens follow these rules; mockups use the tokens in
  `web/src/styles.css`.
- The tokens keep their names (`--accent`, `--border`, `--bad-soft`, ...),
  so pages don't need their own colours.

## Related records

- [#106: Console look for the web UI](https://github.com/ofweb/sietch/issues/106)
