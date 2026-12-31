# bolty-relay

Instant new-mail push for Bolty, without the server ever holding Gmail tokens, thread IDs or mail.

## How it works

1. Each client signs in to Google itself and keeps its own token. macOS uses a Desktop OAuth client with PKCE and stores the refresh token in the Keychain. The extension uses `launchWebAuthFlow` and renews tokens silently.
2. The client registers with the relay once: `POST /devices` with a Google access token. The relay checks the token with Google's tokeninfo endpoint and confirms it was issued to one of your clients. It then stores `HMAC(secret, email)` with a random device token and discards the access token.
3. Every client calls Gmail `users.watch` against the relay's Pub/Sub topic on start and then daily. Gmail keeps one watch per user and project, so repeated calls are harmless. Clients never call `users.stop`, because that would cut push for the user's other devices. An abandoned watch lapses after 7 days.
4. On a mailbox change, Gmail publishes `{emailAddress, historyId}` to the topic. Pub/Sub pushes it to `POST /pubsub` with an OIDC token, and the relay verifies that token.
5. The relay hashes the email, finds that account's devices, and sends each one a payload-free `check`:
   - over `GET /events` (SSE) if the device is connected;
   - otherwise over Web Push if the device registered an endpoint (a sleeping extension).
6. The client calls `history.list` against Gmail directly.

What the relay stores about a device:

- device id
- `sha256(device secret)`
- `HMAC(email)`
- an optional Web Push endpoint
- last-seen time

Devices that stay silent for 30 days are pruned. The relay logs no email addresses.

## View tracking

Off unless the user turns on View tracking in Settings.

1. Before sending, the client makes a random token and calls `POST /pixels` with `sha256(token)`. It then adds an invisible image at `GET /o/bolty/{token}.gif` to the mail. If the relay can't be reached, the mail goes out without the image.
2. When the image loads, the relay records the time against the hashed token and pings the sender's devices. Loads within 30 seconds of the last one count once. The response is the same whether or not the token is known.
3. Clients read new opens from `GET /opens?after=<cursor>` and match the hashes to their own sent mail.

Per tracked mail the relay stores the hashed token, `HMAC(sender email)` and the open times, and deletes them after 90 days. It does not learn the recipient, subject or thread.

A view count is an estimate. Apple Mail and some company filters load images without a person reading the mail, and readers that block images or trackers, Bolty included, never report one. All recipients of a mail share one image, so a view doesn't say who opened it.

## Configuration

| Variable | Required | Meaning |
| --- | --- | --- |
| `BOLTY_RELAY_SECRET` | yes | 32+ random characters. Keys the email HMAC; changing it orphans every device. |
| `BOLTY_RELAY_GOOGLE_CLIENT_IDS` | yes | Comma-separated OAuth client IDs (Desktop + extension Web client). |
| `BOLTY_RELAY_GMAIL_TOPIC` | yes | `projects/<project>/topics/<topic>`. Served to clients from `GET /config`. |
| `BOLTY_RELAY_PUBSUB_AUDIENCE` | yes | Audience set on the push subscription, e.g. `https://relay.example.com/pubsub`. |
| `BOLTY_RELAY_PUBSUB_SERVICE_ACCOUNT` | yes | Email of the service account the push subscription signs as. |
| `BOLTY_RELAY_VAPID_PRIVATE_KEY` | no | Enables Web Push. Generate with `bolty-relay generate-vapid-key`. |
| `BOLTY_RELAY_VAPID_SUBJECT` | with VAPID | `mailto:` or `https:` contact for push services. |
| `BOLTY_RELAY_ADDR` | no | Listen address, default `0.0.0.0:8790`. |
| `BOLTY_RELAY_DATABASE` | no | SQLite path, default `bolty-relay.db` (the Docker image uses `/data/bolty-relay.db`). |
| `RUST_LOG` | no | Log filter, default `info`. |

Run a single instance. Live SSE connections are held in memory and the store is SQLite.

## Google Cloud setup

Do everything in one project: Gmail only accepts `users.watch` from a token whose OAuth client is in the same project as the topic. The commands below assume `PROJECT=<your-project>` and `RELAY=https://relay.example.com`.

1. Enable the APIs:
   ```sh
   gcloud services enable gmail.googleapis.com pubsub.googleapis.com --project $PROJECT
   ```
2. Configure the OAuth consent screen with these scopes:
   - `gmail.modify`
   - `userinfo.email`
   - `userinfo.profile`

   `gmail.modify` is a restricted scope. Testing mode allows up to 100 test users. A public launch needs Google's verification and security assessment.
3. Create the OAuth clients under Google Auth Platform → Clients:
   - **Desktop app**, for macOS. It needs no redirect URI; loopback is allowed automatically. Its secret ships in the app and is not confidential.
   - **Web application**, for the extension. Add the redirect URI `https://<extension-id>.chromiumapp.org/oauth2`. Pin the extension ID with `WXT_EXTENSION_KEY` so it stays stable.
4. Create the topic and let Gmail publish to it:
   ```sh
   gcloud pubsub topics create bolty-gmail-watch --project $PROJECT
   gcloud pubsub topics add-iam-policy-binding bolty-gmail-watch --project $PROJECT \
     --member=serviceAccount:gmail-api-push@system.gserviceaccount.com --role=roles/pubsub.publisher
   ```
5. Create the identity that signs the push requests:
   ```sh
   gcloud iam service-accounts create bolty-relay-push --project $PROJECT
   ```
6. Create the push subscription. Pings older than a few minutes are worthless, so keep retention short:
   ```sh
   gcloud pubsub subscriptions create bolty-relay --project $PROJECT \
     --topic=bolty-gmail-watch \
     --push-endpoint=$RELAY/pubsub \
     --push-auth-service-account=bolty-relay-push@$PROJECT.iam.gserviceaccount.com \
     --push-auth-token-audience=$RELAY/pubsub \
     --ack-deadline=10 --message-retention-duration=10m --expiration-period=never
   ```

Older projects (created before April 2021) also need `roles/iam.serviceAccountTokenCreator` on `bolty-relay-push`. Grant it to the Pub/Sub service agent, `service-<project-number>@gcp-sa-pubsub.iam.gserviceaccount.com`.

## Deploy on Dokploy

1. Create an **Application** from this Git repository and set it to build from a Dockerfile:
   - Dockerfile: `native/crates/bolty-relay/Dockerfile`
   - build context: `native`
2. Under **Environment**, set the variables from the table above. Keep the default `BOLTY_RELAY_ADDR`.
3. Under **Mounts**, add a volume mounted at `/data` so the SQLite database survives redeploys.
4. Under **Domains**, add `relay.example.com` with container port `8790` and HTTPS (Let's Encrypt). Traefik passes SSE through unbuffered.
5. Keep one replica. Use `GET /health` (it returns `ok`) as the health check.
6. Deploy, then check:
   ```sh
   curl https://relay.example.com/health
   curl https://relay.example.com/config
   ```
   `/config` should return your topic and VAPID public key.

To get a VAPID key, run `docker run --rm <image> generate-vapid-key` and put the private key into `BOLTY_RELAY_VAPID_PRIVATE_KEY`. Rotating it makes every extension resubscribe on its next start.

To run the same image elsewhere, build from `native/` with:

```sh
docker build -f crates/bolty-relay/Dockerfile -t bolty-relay .
```

## Client configuration

- **macOS:** set these in the monorepo `.env`, then run `native/scripts/dev-macos.sh`:
  - `BOLTY_RELAY_URL`
  - `BOLTY_GOOGLE_DESKTOP_CLIENT_ID`
  - `BOLTY_GOOGLE_DESKTOP_CLIENT_SECRET`
- **Extension:** set these, then build:
  - `WXT_RELAY_URL`
  - `WXT_GOOGLE_CLIENT_ID` (the Web client)
  - `WXT_EXTENSION_KEY`

Without a relay URL both clients poll Gmail every 5 minutes.

## Local development

`bun run dev:relay` runs the relay on `127.0.0.1:8790`. It reads the `BOLTY_RELAY_*` values from the root `.env` and keeps its database in `native/target/`.

Pub/Sub can only push to a public HTTPS URL. To test real pushes locally, point a tunnel hostname at port 8790 and create a second push subscription aimed at it. Set that subscription's audience as `BOLTY_RELAY_PUBSUB_AUDIENCE`.

## API

| Route | Auth | Purpose |
| --- | --- | --- |
| `GET /health` | — | Liveness. |
| `GET /config` | — | `{gmailTopic, vapidPublicKey}`. |
| `POST /devices` | Google access token in body | `{accessToken, pushEndpoint?}` → `201 {deviceToken}`. |
| `PUT /devices/current` | `Bearer <deviceToken>` | `{pushEndpoint}`; also marks the device alive. Clients call it with every watch renewal. |
| `DELETE /devices/current` | `Bearer <deviceToken>` | Forget the device and close its streams. |
| `GET /events` | `Bearer <deviceToken>` | SSE: `event: check` on connect and on every change, plus a keepalive every 25 s. |
| `POST /pubsub` | Pub/Sub OIDC | Gmail notifications. |

Push endpoints are limited to known push services: FCM, Mozilla, Apple and Windows.
