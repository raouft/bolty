# Bolty landing page

A single static page at `apps/landing` (Astro), separate from the product UI. Its one action is **Add to Chrome**, which goes to the Chrome Web Store.

## Who it's for

People who live on the keyboard and get too much email. The pitch is ownership first, then speed: the mailbox is on your own computer, so nothing waits on a server.

## Voice

Calm and plain. Short sentences, no exclamation points, no "supercharge" or "blazing". Say what happens, not how impressive it is.

- Say "agent" for AI apps, never one vendor. Any MCP client can connect (`native/docs/mcp.md`).
- Don't explain that the demo's mail is invented.

## Claims, and what they rest on

- Mail, search and sign-in stay on the computer. The relay only sends "check now" (`AGENTS.md`, Architecture Notes).
- Works offline: read, search, archive and write, sent when the connection returns.
- Tab completion learns from sent mail, locally.
- Undo send takes 5 to 30 seconds. Follow-up reminders cancel themselves when a reply arrives.
- Tracker blocking names who was blocked.
- Agents connect on the Mac only, off by default, with sending as a separate switch.

Check a claim against the product before changing it.
