// Runs Bolty's engine over the demo mail, so the page ships its output instead of the 6 MB engine.
// Run `bun demo/render.mjs` after changing mail.ts or the email renderer. Needs native/scripts/build-wasm.sh first.
import { readFileSync, writeFileSync } from "node:fs";
import { CONVERSATIONS } from "./mail.ts";

const pkg = new URL("../../../packages/core-wasm/pkg/", import.meta.url);
const wasm = await import(new URL("bolty_wasm.js", pkg).href);
wasm.initSync({ module: readFileSync(new URL("bolty_wasm_bg.wasm", pkg)) });

const sample = "QQSAMPLEQQ";
const out = { sample, sampleMark: sample };
for (const appearance of ["Light", "Dark"]) {
  for (const block of [true, false]) {
    const table = (out[`${appearance}:${block}`] = {});
    const add = (html, text) => {
      table[html || text] = wasm.renderEmail(html, text, Boolean(html), { appearance, font_base_url: "https://fonts.invalid/", block_trackers: block });
    };
    add("", sample);
    for (const { mails } of CONVERSATIONS) for (const mail of mails) add(mail.html ?? "", mail.text ?? "");
  }
}
writeFileSync(new URL("./rendered.json", import.meta.url), JSON.stringify(out));
