# Landing page design

## Concept

One evening at a cabin. The page opens at dawn, night falls as the app rises over the hill, morning returns for the features, and the page ends in the dark with the cabin light going off.

## Look

- References: Mercury for restraint, tryeclipse.com for the scenery and the pinned hero.
- Calibre throughout. Display sizes are large and light on weight.
- One hue. The page is `#eceff8`, cards sit a shade below it, panels a shade above, and `--accent` (indigo) appears once per drawing. No second accent.
- Feature drawings are simplified, not screenshots. Each shows one idea with as few parts as it can.
- Bigger cards get the features worth showing off: commands, Tab, search and agents.

## Motion

- Lenis evens out the wheel. Touch keeps native scrolling.
- The hero runs on `ViewTimeline`, so the browser moves it without script on each frame. Without it, `paint()` does the same work on scroll.
- Read layout only on resize, never while scrolling. Keep the demo's frame from taking pointer events until it is clicked, or it swallows the wheel.
- Each feature card plays once on arrival, again on hover, and stops when touched.
- `prefers-reduced-motion` turns off smooth scrolling and shows finished states.

## The demo

`demo/` mounts the real `BoltyApp` from `@bolty/ui` over an in-memory engine (`core.ts`) and invented mail (`mail.ts`). `bun run demo` builds it to `public/demo` (not committed); `dev` and `build` run it first. `rendered.json` is the Rust renderer's output for that mail. Regenerate it with `bun demo/render.mjs` after changing the mail.

The app screenshots in `public/img` are taken from this demo at 2x. Retake them when the product UI changes visibly.
