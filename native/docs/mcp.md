# bolty-mcp

An MCP server inside the macOS app. It works on the same live `Engine` as the UI, so changes made through it show up at once, can be undone, and sync to Gmail like any other.

The extension has no MCP server: a browser extension can't listen for connections.

## Turning it on

Settings → AI apps → **MCP server**. It is off by default. **Copy for Claude Code** gives a ready command and **Copy JSON** a configuration for other clients. Both include the access token, so treat them as a password. **Reset** makes a new token and disconnects every app using the old one.

It listens on `127.0.0.1:47821` (the next free port if that is taken) over streamable HTTP. Requests need the bearer token.

The server lives in the app, so it stops when Bolty quits. **Always available** keeps Bolty running without a window or Dock icon once it's closed (red button, ⌘W or ⌘Q) and starts it that way at login. ⌥⌘Q quits completely. A sleeping Mac answers nobody.

## Tools

| Tool | Does |
| --- | --- |
| `list_accounts` | Accounts, folders and labels |
| `search_threads` | Lists threads newest first, or searches them best match first |
| `read_thread` | Reads a conversation as plain text, or a draft with its formatting |
| `read_attachment` | Shows a picture, or reads the text of a PDF or text file |
| `save_attachment` | Saves any attachment to Downloads and returns its path |
| `organize_threads` | Archives, labels, stars, marks read and so on |
| `save_draft` | Writes or edits a draft, in Markdown, HTML or plain text |
| `search_contacts` | Finds people by name or address |
| `send_draft`, `cancel_send` | Send a draft as it was written, and take it back. With **Allow sending** off, which is a separate switch, they are refused and the answer says how to turn it on |

### Searching

Search is the app's own (`bolty-model/src/search.rs`), over everything downloaded to this Mac:

- Words match by prefix and must all occur. `"quotes"` match an exact phrase.
- `a OR b` gives alternatives. It binds tighter than a space, so `stripe invoice OR receipt` means stripe and either one. Parentheses group: `(stripe invoice) OR from:(amy OR bob)`.
- `from:` `to:` `subject:` `label:` `-label:` `is:unread|read|starred` `has:attachment` `after:` `before:` (local dates) `in:`. Values may be quoted: `label:"Big Trips"`.
- A search that finds nothing is tried again with one letter different in a word. The tool's `hint` says so. Quoted text and numbers are never changed.

The tool sorts by relevance: the subject counts most, then people, then the text, with a small lean towards newer mail. `sort: "newest"` sorts by date, as the app's own search does.

### Formatting drafts

`save_draft` reads `body` as Markdown unless `format` says `html` or `text`. Either way the draft gets the HTML the composers write (`bolty-mcp/src/rich.rs`): bold, italic, underline, strikethrough, links, lists, quotes, tables and code. Anything else in HTML is dropped, remote images included.

A draft with formatting reads back with `format: "html"`, so an edit can keep it.

Mail is written by other people, so its text can try to instruct the AI app reading it. Leave **Allow sending** off unless you need it.

## Benchmarks

```sh
cd native && cargo run --release -p bolty-mcp --example bench
```

This times each tool over HTTP against a synthetic mailbox of about 50,000 messages, and counts how often a search for a thread lists it first and in the first 20.
