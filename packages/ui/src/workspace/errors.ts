export function sanitizeUserFacingErrorMessage(message: string): string {
  const normalized = message.trim();
  if (!normalized) {
    return 'Something went wrong. Bolty will keep retrying in the background.';
  }

  if (/quota|rate ?limit|429|backoff/i.test(normalized)) {
    return 'Gmail is temporarily throttling requests. Bolty will keep working locally and retry automatically.';
  }

  if (/\b401\b|unauthorized|invalid authentication credentials/i.test(normalized)) {
    return 'Gmail rejected the sign-in for an account. Bolty will retry; if this keeps showing, reconnect that account.';
  }

  if (isTransientErrorMessage(normalized)) {
    return 'Connection problem. Bolty is reading from the local cache and will retry automatically.';
  }

  if (normalized.length > 160) {
    return `${normalized.slice(0, 157)}…`;
  }

  return normalized;
}

export function isTransientErrorMessage(message: string): boolean {
  return /unreachable|network|fetch|offline|timeout|timed out|socket|quota|rate ?limit|429|backoff/i.test(message);
}
