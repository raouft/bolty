/// <reference types="wxt/client" />

interface ImportMetaEnv {
  readonly WXT_RELAY_URL: string;
  readonly WXT_GOOGLE_CLIENT_ID: string;
  readonly WXT_WEB_APP_URL: string;
  /** Dev builds only: where `startDevLog` posts log lines. */
  readonly WXT_DEV_LOG_URL: string;
}
